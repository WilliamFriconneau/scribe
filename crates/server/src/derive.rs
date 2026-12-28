// SPDX-License-Identifier: AGPL-3.0-only
//! Derived data of the stored files: today, the thumbnails of the files shown on the home page.
//!
//! `accounts/<id>/derive.db` sits next to the account database, is encrypted with the same
//! key and holds nothing that cannot be rebuilt from the journal and the blobs. A thumbnail
//! is made on first request, by `pdftoppm` and `ffmpeg` run in a restricted process: no
//! network, no access to the data directory, memory, processor and time bounded.

use std::collections::{BTreeSet, HashMap};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use arcula_core::{FileRecord, FileStatus, State};
use axum::extract::{Path as UrlPath, State as AppState};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use rusqlite::{Connection, OptionalExtension};

use crate::App;

/// First argument of the helper process that confines itself before running a tool.
pub const SANDBOX_ARG: &str = "__derive-sandbox";
/// Largest source a thumbnail is made from.
const MAX_SOURCE: u64 = 50_000_000;
/// Largest preview image accepted at deposit.
pub const MAX_PREVIEW: usize = 2_000_000;
const MAX_THUMB: u64 = 1_000_000;
const MAX_ADDRESS_SPACE: u64 = 1 << 30;
const CPU_SECONDS: u64 = 10;
const WALL: Duration = Duration::from_secs(15);

/// One thumbnail at a time: the server is shared.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// Open derived databases, with the key each was opened with: deriving a SQLCipher key
/// takes a noticeable time, too long to pay on every page and picture.
static OPENED: LazyLock<Mutex<HashMap<PathBuf, (Option<String>, Connection)>>> = LazyLock::new(Default::default);

/// Marks a response the browser may keep but must revalidate (checked by `no_store`).
#[derive(Clone, Copy)]
pub struct PrivateRevalidate;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Png,
    Jpeg,
    Webp,
    Gif,
    Pdf,
}

/// Recognised by content, never by the declared name or type.
pub fn sniff(bytes: &[u8]) -> Option<Kind> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(Kind::Png)
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        Some(Kind::Jpeg)
    } else if bytes.len() > 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        Some(Kind::Webp)
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some(Kind::Gif)
    } else if bytes.starts_with(b"%PDF-") {
        Some(Kind::Pdf)
    } else {
        None
    }
}

/// The files of the account that its owner can read: what the home page may show.
pub(crate) fn home_files<'a>(state: &'a State, account: &str) -> Vec<&'a FileRecord> {
    state
        .files
        .values()
        .filter(|f| f.account == account && f.status == FileStatus::Active && !state.is_retired(account, &f.space))
        .collect()
}

/// Hash of the content a thumbnail is made from: the preview given at deposit, else the file.
fn source(file: &FileRecord) -> &str {
    file.preview.as_deref().unwrap_or(&file.sha256)
}

fn account_dir(app: &App, account: &str) -> PathBuf {
    app.accounts_dir.join(account)
}

/// Removes the derived database of one account; it is rebuilt on demand.
pub fn drop_db(dir: &Path) {
    opened().remove(&dir.join("derive.db"));
    remove_files(dir);
}

fn opened() -> MutexGuard<'static, HashMap<PathBuf, (Option<String>, Connection)>> {
    OPENED.lock().unwrap_or_else(PoisonError::into_inner)
}

fn remove_files(dir: &Path) {
    let _ = std::fs::remove_file(dir.join("derive.db"));
    let _ = std::fs::remove_file(dir.join("derive.db-journal"));
}

fn open_with(path: &Path, key: Option<&str>) -> rusqlite::Result<Connection> {
    let conn = Connection::open(path)?;
    if let Some(key) = key {
        conn.pragma_update(None, "key", key)?;
    }
    conn.busy_timeout(Duration::from_secs(5))?;
    conn.execute_batch(
        "PRAGMA secure_delete = ON;
         CREATE TABLE IF NOT EXISTS thumbs (source TEXT PRIMARY KEY, webp BLOB, created_at INTEGER NOT NULL);
         CREATE TABLE IF NOT EXISTS texts (source TEXT PRIMARY KEY, plain TEXT NOT NULL, created_at INTEGER NOT NULL);",
    )?;
    Ok(conn)
}

/// Works on the derived database, under the key of the account. `None` while the memory is
/// locked or when the database cannot be used.
fn with_db<T>(app: &App, account: &str, work: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Option<T> {
    let dir = account_dir(app, account);
    let key = if crate::keyring::Keyring::path(&dir).exists() {
        Some(app.unlock_keys.lock().ok()?.get(account).cloned()?)
    } else {
        None
    };
    let path = dir.join("derive.db");
    let mut opened = opened();
    if !path.exists() || opened.get(&path).is_some_and(|(used, _)| *used != key) {
        opened.remove(&path);
    }
    if !opened.contains_key(&path) {
        let conn = open_with(&path, key.as_deref()).or_else(|_| {
            // Another key, or a damaged file: nothing in it is precious.
            remove_files(&dir);
            open_with(&path, key.as_deref())
        });
        let conn = conn.ok()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        }
        opened.insert(path.clone(), (key, conn));
    }
    work(&opened.get(&path)?.1).ok()
}

/// Removes what no longer belongs to an active file (retired or replaced).
pub fn prune(app: &App, account: &str, state: &State) {
    if !account_dir(app, account).join("derive.db").exists() {
        return;
    }
    let files = home_files(state, account);
    let live_source: BTreeSet<&str> = files.iter().map(|f| source(f)).collect();
    let live_sha: BTreeSet<&str> = files.iter().map(|f| f.sha256.as_str()).collect();
    with_db(app, account, |conn| {
        let thumbs: Vec<String> = conn
            .prepare("SELECT source FROM thumbs")?
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for gone in thumbs.iter().filter(|s| !live_source.contains(s.as_str())) {
            conn.execute("DELETE FROM thumbs WHERE source = ?1", [gone])?;
        }
        let texts: Vec<String> = conn
            .prepare("SELECT source FROM texts")?
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for gone in texts.iter().filter(|s| !live_sha.contains(s.as_str())) {
            conn.execute("DELETE FROM texts WHERE source = ?1", [gone])?;
        }
        Ok(())
    });
}

/// A file found by its name or by the plain text extracted from its content.
#[derive(Clone, Debug)]
pub(crate) struct FileHit {
    pub id: String,
    pub name: String,
    pub space: String,
    pub excerpt: String,
    pub at: i64,
}

const MAX_TEXT_SOURCE: u64 = 2_000_000;
const MAX_PDF_SOURCE: u64 = 10_000_000;
const MAX_TEXT_CHARS: usize = 200_000;

fn text_extension(name: &str) -> Option<String> {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_uppercase())?;
    ["HTML", "HTM", "JSON", "TXT", "MD", "CSV", "PDF"].contains(&ext.as_str()).then_some(ext)
}

fn within_text_limit(file: &FileRecord, extension: &str) -> bool {
    file.size <= if extension == "PDF" { MAX_PDF_SOURCE } else { MAX_TEXT_SOURCE }
}

/// Texte d'un PDF, lu par `pdftotext` dans le même processus isolé que les vignettes.
fn pdf_text(bytes: &[u8]) -> Option<String> {
    let work = Work::new()?;
    let dir = work.0.as_path();
    std::fs::write(dir.join("in.pdf"), bytes).ok()?;
    let input = dir.join("in.pdf").to_string_lossy().into_owned();
    let output = dir.join("out.txt").to_string_lossy().into_owned();
    let args = ["-enc", "UTF-8", input.as_str(), output.as_str()];
    if !confined(dir, "pdftotext", &args) {
        return None;
    }
    let out = std::fs::read(dir.join("out.txt")).ok()?;
    Some(collapse(&String::from_utf8_lossy(&out)))
}

fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn decode_entities(text: &str) -> String {
    text.replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&amp;", "&")
}

fn strip_html(input: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let mut out = String::new();
    let mut i = 0;
    while let Some(offset) = input[i..].find('<') {
        let a = i + offset;
        out.push_str(&input[i..a]);
        if input[a..].starts_with("<!--") {
            i = input[a + 4..].find("-->").map_or(input.len(), |end| a + 4 + end + 3);
            continue;
        }
        let Some(end) = input[a..].find('>') else { i = input.len(); break };
        let tag = &lower[a + 1..a + end];
        let name = tag.trim_start_matches('/').split(|c: char| c.is_whitespace() || c == '/').next().unwrap_or("");
        i = a + end + 1;
        if !tag.starts_with('/') && (name == "script" || name == "style") {
            let close = format!("</{name}");
            if let Some(at) = lower[i..].find(&close) {
                i = lower[i + at..].find('>').map_or(input.len(), |rel| i + at + rel + 1);
            } else {
                i = input.len();
            }
        }
    }
    out.push_str(&input[i..]);
    collapse(&decode_entities(&out))
}

fn collect_json(value: &serde_json::Value, out: &mut Vec<String>) {
    match value {
        serde_json::Value::String(s) => out.push(s.clone()),
        serde_json::Value::Number(n) => out.push(n.to_string()),
        serde_json::Value::Bool(b) => out.push(b.to_string()),
        serde_json::Value::Array(items) => items.iter().for_each(|v| collect_json(v, out)),
        serde_json::Value::Object(map) => map.values().for_each(|v| collect_json(v, out)),
        serde_json::Value::Null => {}
    }
}

fn plain_text(bytes: &[u8], extension: &str) -> Option<String> {
    let raw = String::from_utf8_lossy(bytes);
    let text = match extension {
        "HTML" | "HTM" => strip_html(&raw),
        "MD" => strip_html(&crate::md::to_plain(&raw)),
        "JSON" => {
            let value: serde_json::Value = serde_json::from_slice(bytes).ok()?;
            let mut parts = Vec::new();
            collect_json(&value, &mut parts);
            collapse(&parts.join(" "))
        }
        "PDF" => pdf_text(bytes)?,
        _ => collapse(&raw),
    };
    Some(text.chars().take(MAX_TEXT_CHARS).collect())
}

pub(crate) fn excerpt_terms(plain: &str, terms: &[String]) -> String {
    let folded = crate::dedup::fold(plain);
    let Some(found) = terms.iter().find_map(|term| crate::dedup::matching_variant(&folded, term)) else {
        return plain.chars().take(160).collect();
    };
    excerpt(plain, &found)
}

pub(crate) fn excerpt(plain: &str, needle: &str) -> String {
    let mut folded = String::new();
    let mut places: Vec<(usize, usize)> = Vec::new();
    for (position, character) in plain.char_indices() {
        for kept in crate::dedup::fold(&character.to_string()).chars() {
            folded.push(kept);
            places.push((position, character.len_utf8()));
        }
    }
    let Some(found) = folded.find(needle) else {
        return plain.chars().take(160).collect();
    };
    let first = folded[..found].chars().count();
    let last = folded[..found + needle.len()].chars().count().saturating_sub(1);
    let (start_orig, end_orig) = match (places.get(first), places.get(last)) {
        (Some((start, _)), Some((end, size))) => (*start, end + size),
        _ => return plain.chars().take(160).collect(),
    };
    let mut start = start_orig;
    for _ in 0..80 {
        if start == 0 { break; }
        start -= 1;
        while start > 0 && !plain.is_char_boundary(start) { start -= 1; }
    }
    let mut end = end_orig;
    for _ in 0..80 {
        if end >= plain.len() { break; }
        end += 1;
        while end < plain.len() && !plain.is_char_boundary(end) { end += 1; }
    }
    let mut text = plain[start..end].to_string();
    if start > 0 { text.insert(0, '…'); }
    if end < plain.len() { text.push('…'); }
    text
}

/// Plain text extracted from one text-like file, cached in `derive.db`; empty if none.
pub(crate) fn file_text(app: &App, account: &str, file: &FileRecord) -> String {
    let Some(extension) = text_extension(&file.name) else { return String::new() };
    if !within_text_limit(file, &extension) {
        return String::new();
    }
    let cached = with_db(app, account, |conn| {
        conn.query_row("SELECT plain FROM texts WHERE source = ?1", [&file.sha256], |row| row.get::<_, String>(0)).optional()
    });
    if let Some(Some(plain)) = cached {
        return plain;
    }
    let Ok(bytes) = crate::files::read_blob(app, account, &file.sha256) else { return String::new() };
    let Some(plain) = plain_text(&bytes, &extension) else { return String::new() };
    let _ = with_db(app, account, |conn| {
        conn.execute(
            "INSERT OR REPLACE INTO texts (source, plain, created_at) VALUES (?1, ?2, ?3)",
            rusqlite::params![file.sha256, plain, arcula_core::now()],
        )
    });
    plain
}

/// Files matching by name or by extracted text; extraction is cached in `derive.db`.
pub(crate) fn search_files(app: &App, account: &str, state: &State, needle: &str) -> (Vec<FileHit>, bool) {
    let words = crate::dedup::terms(needle);
    if words.is_empty() {
        return (Vec::new(), false);
    }
    let files: Vec<FileRecord> = home_files(state, account).into_iter().cloned().collect();
    if files.is_empty() {
        return (Vec::new(), false);
    }
    let known: BTreeSet<String> = with_db(app, account, |conn| {
        conn.prepare("SELECT source FROM texts")?.query_map([], |row| row.get(0))?.collect()
    })
    .unwrap_or_default();
    for file in &files {
        if known.contains(&file.sha256) {
            continue;
        }
        let Some(extension) = text_extension(&file.name) else { continue };
        if !within_text_limit(file, &extension) {
            continue;
        }
        let Ok(bytes) = crate::files::read_blob(app, account, &file.sha256) else { continue };
        let Some(plain) = plain_text(&bytes, &extension) else { continue };
        let _ = with_db(app, account, |conn| {
            conn.execute(
                "INSERT OR REPLACE INTO texts (source, plain, created_at) VALUES (?1, ?2, ?3)",
                rusqlite::params![file.sha256, plain, arcula_core::now()],
            )
        });
    }
    let stored: HashMap<String, String> = with_db(app, account, |conn| {
        conn.prepare("SELECT source, plain FROM texts")?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect()
    })
    .unwrap_or_default();
    let mut hits: Vec<FileHit> = Vec::new();
    for file in files {
        let named = crate::dedup::has_terms(&crate::dedup::fold(&file.name), &words);
        let extractable = text_extension(&file.name).is_some_and(|ext| within_text_limit(&file, &ext));
        let plain = if extractable { stored.get(&file.sha256) } else { None };
        let in_text = plain.is_some_and(|text| crate::dedup::has_terms(&crate::dedup::fold(text), &words));
        let in_note = file.note.as_deref().is_some_and(|note| crate::dedup::has_terms(&crate::dedup::fold(note), &words));
        if named || in_text || in_note {
            let piece = if in_text {
                excerpt_terms(plain.expect("texte présent"), &words)
            } else if in_note {
                excerpt_terms(file.note.as_deref().unwrap_or(""), &words)
            } else {
                plain.map_or_else(|| file.name.clone(), |text| excerpt_terms(text, &words))
            };
            hits.push(FileHit { id: file.id, name: file.name, space: file.space, excerpt: piece, at: file.created_at });
        }
    }
    hits.sort_by_key(|hit| std::cmp::Reverse((hit.at, hit.id.clone())));
    let capped = hits.len() > 50;
    hits.truncate(50);
    (hits, capped)
}

/// Turns this process into a confined one and runs `tool`. Arguments: the only writable
/// directory, then the tool and its arguments. Never returns on success.
#[cfg(target_os = "linux")]
fn confine_and_exec(args: &[OsString]) -> Result<(), String> {
    use landlock::{path_beneath_rules, Access, AccessFs, Ruleset, RulesetAttr, RulesetCreatedAttr, RulesetStatus, ABI};
    use seccompiler::{BpfProgram, SeccompAction, SeccompFilter};
    use std::os::unix::process::CommandExt;

    let [work, tool, rest @ ..] = args else { return Err("arguments".into()) };
    let abi = ABI::V3;
    let text = |e: landlock::RulesetError| e.to_string();
    let status = Ruleset::default()
        .handle_access(AccessFs::from_all(abi))
        .map_err(text)?
        .create()
        .map_err(text)?
        .add_rules(path_beneath_rules(
            ["/usr", "/lib", "/lib64", "/bin", "/etc/ld.so.cache", "/etc/fonts", "/var/cache/fontconfig"],
            AccessFs::from_read(abi),
        ))
        .map_err(text)?
        .add_rules(path_beneath_rules(["/dev/null"], AccessFs::ReadFile | AccessFs::WriteFile))
        .map_err(text)?
        .add_rules(path_beneath_rules([work], AccessFs::from_all(abi)))
        .map_err(text)?
        .restrict_self()
        .map_err(text)?;
    if status.ruleset == RulesetStatus::NotEnforced {
        return Err("Landlock indisponible".into());
    }
    let denied = [
        libc::SYS_socket,
        libc::SYS_socketpair,
        libc::SYS_connect,
        libc::SYS_bind,
        libc::SYS_io_uring_setup,
        libc::SYS_ptrace,
        libc::SYS_process_vm_readv,
        libc::SYS_process_vm_writev,
    ];
    let filter = SeccompFilter::new(
        denied.into_iter().map(|call| (call as i64, Vec::new())).collect(),
        SeccompAction::Allow,
        SeccompAction::Errno(libc::EPERM as u32),
        std::env::consts::ARCH.try_into().map_err(|_| "architecture".to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let program: BpfProgram = filter.try_into().map_err(|e: seccompiler::BackendError| e.to_string())?;
    seccompiler::apply_filter(&program).map_err(|e| e.to_string())?;
    Err(Command::new(tool).args(rest).exec().to_string())
}

#[cfg(not(target_os = "linux"))]
fn confine_and_exec(_args: &[OsString]) -> Result<(), String> {
    Err("Linux seulement".into())
}

/// Entry point of the helper process, called by `main` before anything else starts.
pub fn sandbox_main(args: Vec<OsString>) -> std::process::ExitCode {
    if let Err(reason) = confine_and_exec(&args) {
        eprintln!("derive: {reason}");
    }
    std::process::ExitCode::from(70)
}

/// The executable that serves as sandbox helper (tests point it to the built binary).
fn worker() -> Option<PathBuf> {
    match std::env::var_os("SCRIBE_THUMB_WORKER") {
        Some(path) => Some(PathBuf::from(path)),
        None => std::env::current_exe().ok(),
    }
}

/// Runs one tool, confined to `work`, within the limits. False on any failure.
fn confined(work: &Path, tool: &str, args: &[&str]) -> bool {
    let Some(worker) = worker() else { return false };
    let child = Command::new("prlimit")
        .arg(format!("--as={MAX_ADDRESS_SPACE}"))
        .arg(format!("--cpu={CPU_SECONDS}"))
        .arg(format!("--fsize={MAX_SOURCE}"))
        .arg("--core=0")
        .arg("--")
        .arg(worker)
        .arg(SANDBOX_ARG)
        .arg(work)
        .arg(tool)
        .args(args)
        .current_dir(work)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else { return false };
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) if started.elapsed() < WALL => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

struct Work(PathBuf);

impl Work {
    fn new() -> Option<Work> {
        let path = std::env::temp_dir().join(format!("scribe-derive-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir(&path).ok()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).ok()?;
        }
        Some(Work(path))
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A WebP image at most 480 pixels wide, or nothing when the content cannot be read.
pub fn render(bytes: &[u8]) -> Option<Vec<u8>> {
    let kind = sniff(bytes)?;
    let work = Work::new()?;
    let dir = work.0.as_path();
    let path = |name: &str| dir.join(name).to_string_lossy().into_owned();
    std::fs::write(dir.join("in"), bytes).ok()?;
    let (input, demuxer) = match kind {
        Kind::Png => (path("in"), "png_pipe"),
        Kind::Jpeg => (path("in"), "jpeg_pipe"),
        Kind::Webp => (path("in"), "webp_pipe"),
        Kind::Gif => (path("in"), "gif"),
        Kind::Pdf => {
            let args = ["-f", "1", "-l", "1", "-singlefile", "-scale-to", "480", "-png", &path("in"), &path("page")];
            if !confined(dir, "pdftoppm", &args) {
                return None;
            }
            (path("page.png"), "png_pipe")
        }
    };
    let out = path("out.webp");
    let args = [
        "-nostdin", "-loglevel", "error", "-protocol_whitelist", "file", "-max_pixels", "40000000",
        "-threads", "1", "-f", demuxer, "-i", &input, "-frames:v", "1", "-vf", "scale='min(480,iw)':-2",
        "-c:v", "libwebp", "-quality", "70", "-f", "webp", &out,
    ];
    if !confined(dir, "ffmpeg", &args) {
        return None;
    }
    let size = std::fs::metadata(&out).ok()?.len();
    if size == 0 || size > MAX_THUMB {
        return None;
    }
    std::fs::read(&out).ok()
}

/// The visible file with this id, in the memory of the account.
fn visible_file(app: &App, account: &str, id: &str) -> Option<FileRecord> {
    let store = app.memory(account)?;
    let state = store.state().ok()?;
    let file = home_files(&state, account).into_iter().find(|f| f.id == id)?.clone();
    Some(file)
}

/// The cached thumbnail, made on first use. A failure is cached too.
fn thumbnail(app: &App, account: &str, file: &FileRecord) -> Option<Vec<u8>> {
    let key = source(file);
    let cached = || {
        with_db(app, account, |conn| {
            conn.query_row("SELECT webp FROM thumbs WHERE source = ?1", [key], |row| row.get::<_, Option<Vec<u8>>>(0))
                .optional()
        })
    };
    // `None` here means a locked or unusable database: nothing is made that cannot be kept.
    if let Some(known) = cached()? {
        return known;
    }
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(known) = cached()? {
        return known;
    }
    let preview = file.preview.as_deref().and_then(|sha| crate::files::read_blob(app, account, sha).ok());
    let bytes = match preview {
        Some(bytes) => Some(bytes),
        None if file.size <= MAX_SOURCE => Some(crate::files::read_blob(app, account, &file.sha256).ok()?),
        None => None,
    };
    let image = bytes.and_then(|bytes| render(&bytes));
    // The file may have been retired or replaced while it was being read.
    visible_file(app, account, &file.id)?;
    with_db(app, account, |conn| {
        conn.execute(
            "INSERT OR REPLACE INTO thumbs (source, webp, created_at) VALUES (?1, ?2, ?3)",
            rusqlite::params![key, image, arcula_core::now()],
        )
    })?;
    image
}

const PLAIN: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 160 100"><path fill="none" stroke="#8a8f98" stroke-width="3" d="M62 22h24l14 14v42H62zM86 22v14h14"/></svg>"##;

/// GET /app/thumb/{id}: rights are checked on every request, whatever the address says.
pub async fn thumb(AppState(app): AppState<App>, headers: HeaderMap, UrlPath(id): UrlPath<String>) -> Response {
    let missing = || StatusCode::NOT_FOUND.into_response();
    let Some(account) = crate::site::current_account(&app, &headers) else { return missing() };
    let Some(file) = visible_file(&app, &account, &id) else { return missing() };
    let tag = format!("\"{}\"", source(&file));
    let unchanged = headers.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()) == Some(tag.as_str());
    let mut response = if unchanged {
        StatusCode::NOT_MODIFIED.into_response()
    } else {
        let task = tokio::task::spawn_blocking(move || thumbnail(&app, &account, &file));
        match task.await.ok().flatten() {
            Some(webp) => ([(header::CONTENT_TYPE, "image/webp")], webp).into_response(),
            // Plain card, never cached under the tag of the file: it may be readable later.
            None => return ([(header::CONTENT_TYPE, "image/svg+xml")], PLAIN).into_response(),
        }
    };
    let out = response.headers_mut();
    if let Ok(value) = HeaderValue::from_str(&tag) {
        out.insert(header::ETAG, value);
    }
    out.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-cache"));
    out.insert(header::VARY, HeaderValue::from_static("Cookie"));
    response.extensions_mut().insert(PrivateRevalidate);
    response
}

/// The thumbnail tag of a file that can have one.
pub(crate) fn picture(file: &FileRecord, extension: &str) -> Option<String> {
    let pictured = file.preview.is_some()
        || (file.size <= MAX_SOURCE && ["PNG", "JPG", "JPEG", "WEBP", "GIF", "PDF"].contains(&extension));
    pictured.then(|| {
        format!(
            r#"<img class="obj-visual{}" src="/app/thumb/{}?v={}" alt="" loading="lazy" decoding="async" width="160" height="100">"#,
            if extension == "PDF" { " obj-top" } else { "" },
            crate::site::escape(&file.id),
            crate::site::escape(source(file).get(..8).unwrap_or("")),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_derived_database_of_an_encrypted_memory_is_encrypted() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("derive.db");
        let conn = open_with(&path, Some("invented passphrase")).unwrap();
        conn.execute("INSERT INTO thumbs (source, webp, created_at) VALUES ('s', x'00', 0)", []).unwrap();
        drop(conn);
        assert!(!std::fs::read(&path).unwrap().starts_with(b"SQLite format 3"));
        assert!(open_with(&path, None).is_err());
        assert!(open_with(&path, Some("another one")).is_err());
    }
}
