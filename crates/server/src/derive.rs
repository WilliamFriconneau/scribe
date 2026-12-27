// SPDX-License-Identifier: AGPL-3.0-only
//! Derived data of the stored files: today, the thumbnails of the files shown on the home page.
//!
//! `accounts/<id>/derive.db` sits next to the account database, is encrypted with the same
//! key and holds nothing that cannot be rebuilt from the journal and the blobs. A thumbnail
//! is made on first request, by `pdftoppm` and `ffmpeg` run in a restricted process: no
//! network, no access to the data directory, memory, processor and time bounded.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use arcula_core::{FileRecord, FileStatus, State};
use axum::body::Bytes;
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
         CREATE TABLE IF NOT EXISTS thumbs (source TEXT PRIMARY KEY, webp BLOB, created_at INTEGER NOT NULL);",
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

/// Sources whose thumbnail is already kept, so a page can show them without a query per card.
pub(crate) fn cached_sources(app: &App, account: &str) -> HashSet<String> {
    if !account_dir(app, account).join("derive.db").exists() {
        return HashSet::new();
    }
    with_db(app, account, |conn| {
        let mut stmt = conn.prepare("SELECT source FROM thumbs WHERE webp IS NOT NULL")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        let mut found = HashSet::new();
        for row in rows {
            found.insert(row?);
        }
        Ok(found)
    })
    .unwrap_or_default()
}

/// True when a thumbnail is already kept for this file (a failed render is not a thumbnail).
pub(crate) fn thumb_known(app: &App, account: &str, file: &FileRecord) -> bool {
    if !account_dir(app, account).join("derive.db").exists() {
        return false;
    }
    let key = source(file);
    with_db(app, account, |conn| {
        conn.query_row("SELECT webp IS NOT NULL FROM thumbs WHERE source = ?1", [key], |row| row.get::<_, bool>(0))
            .optional()
            .map(|found| found.unwrap_or(false))
    })
    .unwrap_or(false)
}

/// Removes what no longer belongs to an active file (retired or replaced).
pub fn prune(app: &App, account: &str, state: &State) {
    if !account_dir(app, account).join("derive.db").exists() {
        return;
    }
    with_db(app, account, |conn| {
        let stored: Vec<String> = conn
            .prepare("SELECT source FROM thumbs")?
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        if stored.is_empty() {
            return Ok(());
        }
        let live: BTreeSet<&str> = home_files(state, account).into_iter().map(source).collect();
        for gone in stored.iter().filter(|s| !live.contains(s.as_str())) {
            conn.execute("DELETE FROM thumbs WHERE source = ?1", [gone])?;
        }
        Ok(())
    });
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

/// POST /app/thumb/{id}: the browser sends the first picture of a 3D part it just opened.
pub async fn save_thumb(
    AppState(app): AppState<App>,
    headers: HeaderMap,
    UrlPath(id): UrlPath<String>,
    body: Bytes,
) -> Response {
    let token = headers.get("x-csrf").and_then(|value| value.to_str().ok()).unwrap_or("");
    let same_site = headers
        .get("sec-fetch-site")
        .and_then(|value| value.to_str().ok())
        .is_none_or(|site| site == "same-origin" || site == "none");
    if !same_site || !crate::site::csrf_ok(&headers, token) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(account) = crate::site::current_account(&app, &headers) else {
        return StatusCode::FORBIDDEN.into_response();
    };
    let Some(file) = visible_file(&app, &account, &id) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let extension = file.name.rsplit_once('.').map(|(_, extension)| extension.to_ascii_uppercase()).unwrap_or_default();
    if !matches!(extension.as_str(), "STL" | "3MF") {
        return StatusCode::BAD_REQUEST.into_response();
    }
    if body.len() > MAX_PREVIEW {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    }
    if !matches!(sniff(&body), Some(Kind::Png | Kind::Jpeg | Kind::Webp)) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let key = source(&file).to_string();
    let bytes = body.to_vec();
    let image = tokio::task::spawn_blocking(move || render(&bytes)).await.ok().flatten();
    let Some(image) = image else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let Some(same) = visible_file(&app, &account, &file.id) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if source(&same) != key.as_str() {
        return StatusCode::CONFLICT.into_response();
    }
    let kept = with_db(&app, &account, |conn| {
        conn.execute(
            "INSERT OR REPLACE INTO thumbs (source, webp, created_at) VALUES (?1, ?2, ?3)",
            rusqlite::params![key, image, arcula_core::now()],
        )
    });
    if kept.is_none() {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    StatusCode::NO_CONTENT.into_response()
}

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

/// The thumbnail tag of a file that can have one without opening it.
pub(crate) fn picture(file: &FileRecord, extension: &str) -> Option<String> {
    let pictured = file.preview.is_some()
        || (file.size <= MAX_SOURCE && ["PNG", "JPG", "JPEG", "WEBP", "GIF", "PDF"].contains(&extension));
    picture_tag(file, extension, pictured)
}

/// The same, plus a 3D part whose thumbnail the browser already sent.
pub(crate) fn picture_cached(file: &FileRecord, extension: &str, cached: &HashSet<String>) -> Option<String> {
    let solid = matches!(extension, "STL" | "3MF") && cached.contains(source(file));
    let pictured = file.preview.is_some()
        || solid
        || (file.size <= MAX_SOURCE && ["PNG", "JPG", "JPEG", "WEBP", "GIF", "PDF"].contains(&extension));
    picture_tag(file, extension, pictured)
}

fn picture_tag(file: &FileRecord, extension: &str, pictured: bool) -> Option<String> {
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
