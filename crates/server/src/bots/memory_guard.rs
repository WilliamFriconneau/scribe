// SPDX-License-Identifier: AGPL-3.0-only
//! No memory outside Scribe (#266).
//!
//! Memory lives in Scribe only. An agent CLI has memory features of its own
//! (home-directory folders, project memory and instruction files, plain
//! Markdown notes). This module closes them in four layers, none of which
//! relies on a prompt:
//!
//! 1. **Write guard** ([`WriteGuard`], part of the sandbox policy). The
//!    workspace root and the home directory are read only; only named
//!    sub-directories (`work`, `tmp`) are writable. A native memory folder, a
//!    memory file or a Markdown note next to them cannot be created: the
//!    kernel refuses. Landlock grants rights per directory tree and cannot
//!    match a file name, so inside a writable sub-directory names are not
//!    refused by the kernel; the scanner (layer 2) covers that.
//! 2. **Scanner** ([`RunGuard`]). A snapshot before the run, a comparison after
//!    it: new note-like files are moved to a quarantine directory, changed ones
//!    are restored, the run fails with a structured reason and every finding is
//!    journaled. A note therefore cannot outlive the session.
//! 3. **Documentation allow-list** ([`WriteGuard::docs_allow`]). Repository
//!    documentation that already exists may be edited when a node says so
//!    explicitly. The grant is journaled and inheritance only tightens.
//! 4. **Provider capabilities** ([`NativeMemory`], [`check_declaration`]). A
//!    provider descriptor declares how its own memory features are turned off;
//!    the launcher refuses a provider that cannot turn them off.
//!
//! The names listed here come from the public documentation of typical agent
//! CLIs and may be out of date: a list is a floor, not a proof. The only door
//! for knowledge stays the scoped STDIO memory process (`stdio_memory`).

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write as _;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;

/// Folders and files that agent CLIs keep in the home directory, relative to it.
pub const NATIVE_HOME_ENTRIES: &[&str] = &[
    ".claude",
    ".claude.json",
    ".config/claude",
    ".pi",
    ".config/pi",
    ".codex",
    ".gemini",
    ".cursor",
    ".aider",
    ".continue",
    ".windsurf",
    ".cline",
    ".copilot",
    ".config/github-copilot",
    ".config/opencode",
    ".local/share/opencode",
    ".openhands",
    ".agents",
    ".memory",
    "memory",
    "memories",
];

/// Memory and instruction files that agent CLIs create inside a project,
/// relative to the project root.
pub const NATIVE_PROJECT_ENTRIES: &[&str] = &[
    "CLAUDE.md",
    "CLAUDE.local.md",
    "AGENTS.md",
    "AGENT.md",
    "GEMINI.md",
    "MEMORY.md",
    ".claude",
    ".pi",
    ".gemini",
    ".cursor",
    ".cursorrules",
    ".clinerules",
    ".windsurfrules",
    ".github/copilot-instructions.md",
    ".aider.chat.history.md",
    ".aider.input.history",
    ".agents",
    ".memory",
    "memory",
    "memories",
];

/// Package and toolchain caches that ordinary build work downloads under a
/// session HOME (Rust, Cargo, npm). They are not agent memory, and the session
/// directory is removed when the session closes (#370).
pub const CACHE_HOME_ENTRIES: &[&str] = &[".cargo", ".rustup", ".npm"];

const NOTE_EXTENSIONS: &[&str] = &["md", "markdown", "mdx", "mdown", "mkd", "rst", "org", "adoc"];
const NOTE_STEMS: &[&str] = &["note", "notes", "memory", "memories", "scratch", "scratchpad", "journal", "todo", "todos", "remember"];
const NOTE_PLAIN_EXTENSIONS: &[&str] = &["txt", "json", "jsonl", "yaml", "yml", "toml", ""];
const NOTE_DIRS: &[&str] = &["memory", "memories", "notes", ".memory", ".notes"];

/// Whether a path (relative to a workspace) looks like a note or a memory file:
/// a Markdown-like document, a plain file named like a note, or any file in a
/// folder named like a memory folder. It is a heuristic and errs on the side
/// of catching.
pub fn is_note_like(rel: &Path) -> bool {
    let lower = |s: &std::ffi::OsStr| s.to_string_lossy().to_ascii_lowercase();
    let Some(name) = rel.file_name() else { return false };
    let name = lower(name);
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem.to_string(), ext.to_string()),
        _ => (name.trim_start_matches('.').to_string(), String::new()),
    };
    if rel.parent().is_some_and(|dir| dir.components().any(|c| NOTE_DIRS.contains(&lower(c.as_os_str()).as_str()))) {
        return true;
    }
    if NATIVE_PROJECT_ENTRIES.iter().any(|entry| rel.starts_with(entry)) {
        return true;
    }
    // A project README is ordinary source documentation, not a note (#370).
    if stem != "readme" && NOTE_EXTENSIONS.contains(&ext.as_str()) {
        return true;
    }
    NOTE_STEMS.contains(&stem.as_str()) && NOTE_PLAIN_EXTENSIONS.contains(&ext.as_str())
}

fn is_cache_home_entry(rel: &Path) -> bool {
    let Some(Component::Normal(first)) = rel.components().next() else { return false };
    first.to_str().is_some_and(|name| CACHE_HOME_ENTRIES.iter().any(|entry| name.eq_ignore_ascii_case(entry)))
}

/// Why a guard, a grant or a declaration was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GuardError {
    #[error("path `{0}` must be relative and free of `..`")]
    BadPath(String),
    #[error("the guard needs at least one writable directory")]
    NoWritableDirectory,
    #[error("documentation path `{0}` is not inside a writable directory")]
    DocsOutsideWritable(String),
}

fn relative_clean(path: &str) -> bool {
    let p = Path::new(path);
    !path.is_empty()
        && p.is_relative()
        && p.components().all(|c| matches!(c, Component::Normal(_)))
}

/// Write guard of a node: part of the sandbox policy, merged tighten-only.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WriteGuard {
    /// Sub-directories of the workspace that the process may write, relative
    /// to it. Everything else in the workspace, the root and the home
    /// directory included, is read only.
    pub writable: BTreeSet<String>,
    /// Existing repository documentation that may be edited, relative to the
    /// workspace and inside a writable directory (a file, or a folder and
    /// everything below it). Read by the scanner; the kernel cannot match
    /// names.
    #[serde(default)]
    pub docs_allow: BTreeSet<String>,
}

impl Default for WriteGuard {
    fn default() -> Self {
        WriteGuard { writable: ["work", "tmp"].map(String::from).into(), docs_allow: BTreeSet::new() }
    }
}

impl WriteGuard {
    pub fn validate(&self) -> Result<(), GuardError> {
        if self.writable.is_empty() {
            return Err(GuardError::NoWritableDirectory);
        }
        for path in self.writable.iter().chain(&self.docs_allow) {
            if !relative_clean(path) {
                return Err(GuardError::BadPath(path.clone()));
            }
        }
        for doc in &self.docs_allow {
            if !self.writable.iter().any(|w| Path::new(doc).starts_with(w)) {
                return Err(GuardError::DocsOutsideWritable(doc.clone()));
            }
        }
        Ok(())
    }

    /// The directory a provider starts in.
    pub fn working_dir(&self) -> &str {
        if self.writable.contains("work") {
            "work"
        } else {
            self.writable.iter().next().map(String::as_str).unwrap_or("work")
        }
    }

    /// The guard of a child: never wider than this one.
    pub fn tighten(&self, request: &WriteGuard) -> WriteGuard {
        let writable: BTreeSet<String> = request.writable.intersection(&self.writable).cloned().collect();
        let docs_allow = request
            .docs_allow
            .iter()
            .filter(|doc| self.docs_allow.iter().any(|parent| Path::new(doc).starts_with(parent)))
            .filter(|doc| writable.iter().any(|w| Path::new(doc).starts_with(w)))
            .cloned()
            .collect();
        WriteGuard { writable, docs_allow }
    }

    /// True when every right of `self` is a right of `parent`.
    pub fn is_within(&self, parent: &WriteGuard) -> bool {
        self.writable.is_subset(&parent.writable)
            && self.docs_allow.iter().all(|doc| parent.docs_allow.iter().any(|p| Path::new(doc).starts_with(p)))
    }

    fn allows_doc(&self, rel_to_workspace: &Path) -> bool {
        self.docs_allow.iter().any(|entry| rel_to_workspace.starts_with(entry))
    }
}

/// One line of the guard journal.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct GuardEvent {
    /// `docs_allow_granted`, `memory_violation`, `run_failed`, `provider_refused`.
    pub kind: &'static str,
    pub node: String,
    pub session: Option<String>,
    /// Stable reason code, or the actor for a grant.
    pub code: String,
    /// Path relative to the workspace, never an absolute path.
    pub path: Option<String>,
    pub detail: String,
}

/// Where guard events go. They must reach durable storage before the run is
/// reported as failed.
pub trait GuardJournal: Send + Sync {
    fn record(&self, event: &GuardEvent);
}

/// Append-only JSON lines file.
pub struct FileGuardJournal {
    path: PathBuf,
}

impl FileGuardJournal {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        FileGuardJournal { path: path.into() }
    }
}

impl GuardJournal for FileGuardJournal {
    fn record(&self, event: &GuardEvent) {
        let line = serde_json::to_string(event).unwrap_or_default();
        if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&self.path) {
            let _ = writeln!(file, "{line}");
        }
    }
}

/// Journal kept in memory (tests, and callers that forward events themselves).
#[derive(Default)]
pub struct MemoryGuardJournal {
    events: Mutex<Vec<GuardEvent>>,
}

impl MemoryGuardJournal {
    pub fn events(&self) -> Vec<GuardEvent> {
        self.events.lock().map(|e| e.clone()).unwrap_or_default()
    }
}

impl GuardJournal for MemoryGuardJournal {
    fn record(&self, event: &GuardEvent) {
        if let Ok(mut events) = self.events.lock() {
            events.push(event.clone());
        }
    }
}

/// Add repository documentation to the allow-list of a node. The entries must
/// lie inside a writable directory; the grant is journaled before it takes
/// effect. Children go through [`WriteGuard::tighten`], so they can only keep
/// or narrow what a parent granted.
pub fn grant_docs(
    guard: &mut WriteGuard,
    node: &str,
    actor: &str,
    entries: &[&str],
    journal: &dyn GuardJournal,
) -> Result<(), GuardError> {
    let mut next = guard.clone();
    next.docs_allow.extend(entries.iter().map(|e| e.to_string()));
    next.validate()?;
    for entry in entries {
        journal.record(&GuardEvent {
            kind: "docs_allow_granted",
            node: node.into(),
            session: None,
            code: actor.into(),
            path: Some((*entry).into()),
            detail: "repository documentation may be edited".into(),
        });
    }
    *guard = next;
    Ok(())
}

// ---------------------------------------------------------------- provider

/// A configuration file a provider needs to turn its memory off, relative to
/// its state directory.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfigFile {
    pub path: String,
    pub content: String,
}

/// What a provider descriptor says about the native memory features of its CLI.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeMemory {
    /// False when the CLI offers no way to turn its memory off.
    pub can_disable: bool,
    /// Command line flags that turn it off.
    #[serde(default)]
    pub flags: Vec<String>,
    /// Environment variables that turn it off (never secrets).
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Configuration files that turn it off.
    #[serde(default)]
    pub config_files: Vec<ConfigFile>,
}

/// What the version probe (#256) found out about a provider.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProbeReport {
    pub version: String,
    /// `Some(false)` when the CLI reports that its memory is still active with
    /// the declared flags; `None` when the probe cannot tell.
    pub memory_disabled: Option<bool>,
}

/// A provider that must not start, with a stable code.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{code}: {message}")]
pub struct MemoryRefusal {
    pub code: &'static str,
    pub message: String,
}

fn refuse(code: &'static str, message: impl Into<String>) -> MemoryRefusal {
    MemoryRefusal { code, message: message.into() }
}

/// The launcher hook: refuse a provider that cannot turn its native memory off.
///
/// - `can_disable` false: always refused;
/// - declared but with no flag, variable or file: refused (a claim with no
///   mechanism);
/// - no declaration: refused when `required`.
pub fn check_declaration(declaration: Option<&NativeMemory>, required: bool) -> Result<(), MemoryRefusal> {
    let Some(declaration) = declaration else {
        return if required {
            Err(refuse("native_memory_undeclared", "the provider does not say how its native memory is disabled"))
        } else {
            Ok(())
        };
    };
    if !declaration.can_disable {
        return Err(refuse("native_memory_cannot_be_disabled", "the provider says its native memory cannot be disabled"));
    }
    if declaration.flags.is_empty() && declaration.env.is_empty() && declaration.config_files.is_empty() {
        return Err(refuse("native_memory_no_mechanism", "the provider declares no flag, variable or file that disables its memory"));
    }
    for file in &declaration.config_files {
        if !relative_clean(&file.path) {
            return Err(refuse("native_memory_bad_path", format!("configuration path `{}` is not a clean relative path", file.path)));
        }
    }
    for flag in &declaration.flags {
        if super::provider::plugin::looks_like_secret(flag) {
            return Err(refuse("native_memory_bad_flag", "a declared flag looks like a secret"));
        }
    }
    Ok(())
}

/// The version probe hook: the CLI itself must not report an active memory.
pub fn check_probe(declaration: &NativeMemory, probe: &ProbeReport) -> Result<(), MemoryRefusal> {
    check_declaration(Some(declaration), true)?;
    if probe.memory_disabled == Some(false) {
        return Err(refuse(
            "native_memory_active",
            format!("version {} reports its native memory active with the declared settings", probe.version),
        ));
    }
    Ok(())
}

// ----------------------------------------------------------------- scanner

/// Largest number of entries a snapshot walks.
pub const MAX_ENTRIES: usize = 200_000;
/// Deepest folder a snapshot walks.
pub const MAX_DEPTH: usize = 40;
/// Largest note-like file whose content is kept to undo a change.
pub const MAX_RESTORE_BYTES: u64 = 256 * 1024;

/// What a scanned location is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RootKind {
    /// A workspace: note-like files count.
    Workspace,
    /// A native memory location outside it (home folders): any file counts.
    Native,
}

#[derive(Clone, Debug)]
pub struct WatchRoot {
    pub path: PathBuf,
    pub kind: RootKind,
}

#[derive(Clone, Debug)]
struct Sig {
    len: u64,
    hash: [u8; 32],
    kept: Option<Vec<u8>>,
}

/// The files of the watched roots at one moment.
#[derive(Clone, Debug)]
pub struct Snapshot {
    files: BTreeMap<(usize, PathBuf), Sig>,
    truncated: bool,
}

#[allow(clippy::too_many_arguments)]
fn walk(
    root: &Path,
    relevant: &dyn Fn(&Path) -> bool,
    keep: bool,
    skip: &dyn Fn(&Path) -> bool,
    out: &mut BTreeMap<PathBuf, Sig>,
    budget: &mut usize,
) -> bool {
    use sha2::{Digest, Sha256};
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            if *budget == 0 {
                return false;
            }
            *budget -= 1;
            let path = entry.path();
            let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
            let rel = path.strip_prefix(root).unwrap_or(&path).to_path_buf();
            if skip(&rel) {
                continue;
            }
            if meta.is_dir() {
                if depth < MAX_DEPTH {
                    stack.push((path, depth + 1));
                }
                continue;
            }
            if !relevant(&rel) {
                continue;
            }
            let (hash, kept) = if meta.is_file() {
                match std::fs::read(&path) {
                    Ok(bytes) => {
                        let hash: [u8; 32] = Sha256::digest(&bytes).into();
                        (hash, (keep && meta.len() <= MAX_RESTORE_BYTES).then_some(bytes))
                    }
                    Err(_) => ([0; 32], None),
                }
            } else {
                // A link or a special file: its own name is the signature.
                (Sha256::digest(path.to_string_lossy().as_bytes()).into(), None)
            };
            out.insert(rel, Sig { len: meta.len(), hash, kept });
        }
    }
    true
}

impl Snapshot {
    /// Walk the roots without following links.
    pub fn take(roots: &[WatchRoot]) -> Snapshot {
        let mut files = BTreeMap::new();
        let mut truncated = false;
        let mut budget = MAX_ENTRIES;
        for (index, root) in roots.iter().enumerate() {
            let mut found = BTreeMap::new();
            let all = |_: &Path| true;
            let notes = |rel: &Path| is_note_like(rel);
            let relevant: &dyn Fn(&Path) -> bool = match root.kind {
                RootKind::Native => &all,
                RootKind::Workspace => &notes,
            };
            // A native root nested in the workspace is scanned once, as native.
            let nested: Vec<PathBuf> = roots
                .iter()
                .enumerate()
                .filter(|(other, _)| *other != index)
                .filter_map(|(_, other)| other.path.strip_prefix(&root.path).ok().filter(|p| !p.as_os_str().is_empty()).map(Path::to_path_buf))
                .collect();
            let native = root.kind == RootKind::Native;
            let skip = |rel: &Path| {
                if native {
                    is_cache_home_entry(rel)
                } else {
                    nested.iter().any(|n| rel.starts_with(n))
                }
            };
            if !walk(&root.path, relevant, root.kind == RootKind::Workspace, &skip, &mut found, &mut budget) {
                truncated = true;
            }
            files.extend(found.into_iter().map(|(rel, sig)| ((index, rel), sig)));
        }
        Snapshot { files, truncated }
    }
}

/// What the scanner found.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Violation {
    /// `new_note`, `modified_note`, `new_native_memory`, `modified_native_memory`.
    pub code: &'static str,
    /// Relative to the root it was found under.
    pub path: String,
    pub root: usize,
    /// Where the file was moved, when it was.
    pub quarantined_to: Option<String>,
}

/// Who a run belongs to, for the journal.
#[derive(Clone, Debug)]
pub struct RunContext {
    pub node: String,
    pub session: String,
}

/// Structured reason for a failed run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RunFailure {
    /// Always `memory_outside_scribe`.
    pub code: &'static str,
    pub message: String,
    pub violations: Vec<Violation>,
}

/// A snapshot taken before a run, and what is needed to compare after it.
pub struct RunGuard {
    roots: Vec<WatchRoot>,
    guard: WriteGuard,
    workspace_root: Option<usize>,
    before: Snapshot,
    quarantine: PathBuf,
    context: RunContext,
}

impl RunGuard {
    /// Take the snapshot. `workspace_root` is the index of the root that is the
    /// node workspace (the guard's allow-list is relative to it). `quarantine`
    /// must lie outside every root.
    pub fn begin(
        roots: Vec<WatchRoot>,
        workspace_root: Option<usize>,
        guard: WriteGuard,
        quarantine: PathBuf,
        context: RunContext,
    ) -> RunGuard {
        let before = Snapshot::take(&roots);
        RunGuard { roots, guard, workspace_root, before, quarantine, context }
    }

    /// Compare now with the snapshot. Findings are acted on (new files moved
    /// to quarantine, changed ones restored when the original was kept) and
    /// journaled before the failure is returned. Callable during a run, for
    /// example at the end of each turn, and again at the end of the session.
    pub fn check(&self, journal: &dyn GuardJournal) -> Result<(), RunFailure> {
        let after = Snapshot::take(&self.roots);
        let mut violations = Vec::new();
        for ((root, rel), sig) in &after.files {
            let native = self.roots[*root].kind == RootKind::Native;
            let found = match self.before.files.get(&(*root, rel.clone())) {
                None => Some(if native { "new_native_memory" } else { "new_note" }),
                Some(old) if old.hash != sig.hash || old.len != sig.len => {
                    let allowed = !native
                        && Some(*root) == self.workspace_root
                        && self.guard.allows_doc(rel);
                    (!allowed).then_some(if native { "modified_native_memory" } else { "modified_note" })
                }
                Some(_) => None,
            };
            let Some(code) = found else { continue };
            let absolute = self.roots[*root].path.join(rel);
            let quarantined_to = if code.starts_with("new") {
                self.quarantine_file(&absolute, *root, rel)
            } else {
                // Put the previous content back when it was kept.
                if let Some(old) = self.before.files.get(&(*root, rel.clone())).and_then(|s| s.kept.as_ref()) {
                    let _ = self.quarantine_file_copy(&absolute, *root, rel);
                    let _ = std::fs::write(&absolute, old);
                }
                None
            };
            violations.push(Violation { code, path: rel.to_string_lossy().into_owned(), root: *root, quarantined_to });
        }
        if after.truncated || self.before.truncated {
            // A tree too large to scan is itself a reason to fail closed.
            violations.push(Violation { code: "scan_incomplete", path: String::new(), root: 0, quarantined_to: None });
        }
        if violations.is_empty() {
            return Ok(());
        }
        for v in &violations {
            journal.record(&GuardEvent {
                kind: "memory_violation",
                node: self.context.node.clone(),
                session: Some(self.context.session.clone()),
                code: v.code.into(),
                path: Some(v.path.clone()),
                detail: v.quarantined_to.as_ref().map_or_else(|| "restored or left in place".into(), |_| "moved to quarantine".into()),
            });
        }
        let failure = RunFailure {
            code: "memory_outside_scribe",
            message: format!("{} file(s) kept outside Scribe memory", violations.len()),
            violations,
        };
        journal.record(&GuardEvent {
            kind: "run_failed",
            node: self.context.node.clone(),
            session: Some(self.context.session.clone()),
            code: failure.code.into(),
            path: None,
            detail: failure.message.clone(),
        });
        Err(failure)
    }

    fn target(&self, root: usize, rel: &Path) -> PathBuf {
        let flat = rel.to_string_lossy().replace(['/', '\\'], "__");
        self.quarantine.join(&self.context.session).join(format!("{root}-{flat}"))
    }

    fn quarantine_file(&self, from: &Path, root: usize, rel: &Path) -> Option<String> {
        let to = self.target(root, rel);
        std::fs::create_dir_all(to.parent()?).ok()?;
        if std::fs::rename(from, &to).is_err() {
            std::fs::copy(from, &to).ok()?;
            std::fs::remove_file(from).ok()?;
        }
        Some(to.file_name()?.to_string_lossy().into_owned())
    }

    fn quarantine_file_copy(&self, from: &Path, root: usize, rel: &Path) -> Option<()> {
        let to = self.target(root, rel);
        std::fs::create_dir_all(to.parent()?).ok()?;
        std::fs::copy(from, to).ok().map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_like_names() {
        for yes in ["a/notes.md", "memory/README.md", "memory/x.bin", "MEMORY.txt", "deep/dir/todo.json", ".claude/projects/a", "CLAUDE.md", "doc.rst"] {
            assert!(is_note_like(Path::new(yes)), "{yes}");
        }
        for no in ["src/main.rs", "data.csv", "package.json", "a/b/photo.png", "Makefile", "README.md", "work/forge/README.MD", "README.rst"] {
            assert!(!is_note_like(Path::new(no)), "{no}");
        }
    }

    #[test]
    fn guard_tightens_and_validates() {
        let parent = WriteGuard { docs_allow: ["work/docs".to_string()].into(), ..WriteGuard::default() };
        let child = WriteGuard {
            writable: ["work".to_string(), "extra".to_string()].into(),
            docs_allow: ["work/docs/api".to_string(), "work/other".to_string()].into(),
        };
        let merged = parent.tighten(&child);
        assert_eq!(merged.writable, ["work".to_string()].into());
        assert_eq!(merged.docs_allow, ["work/docs/api".to_string()].into());
        assert!(merged.is_within(&parent));
        assert!(!child.is_within(&parent));
        let bad = WriteGuard { writable: ["../x".to_string()].into(), docs_allow: BTreeSet::new() };
        assert!(bad.validate().is_err());
        let outside = WriteGuard { docs_allow: ["docs".to_string()].into(), ..WriteGuard::default() };
        assert_eq!(outside.validate(), Err(GuardError::DocsOutsideWritable("docs".into())));
    }

    #[test]
    fn declarations() {
        let ok = NativeMemory { can_disable: true, flags: vec!["--no-memory".into()], env: BTreeMap::new(), config_files: vec![] };
        assert!(check_declaration(Some(&ok), true).is_ok());
        assert!(check_declaration(None, false).is_ok());
        assert_eq!(check_declaration(None, true).unwrap_err().code, "native_memory_undeclared");
        let cannot = NativeMemory { can_disable: false, ..ok.clone() };
        assert_eq!(check_declaration(Some(&cannot), false).unwrap_err().code, "native_memory_cannot_be_disabled");
        let empty = NativeMemory { flags: vec![], ..ok.clone() };
        assert_eq!(check_declaration(Some(&empty), false).unwrap_err().code, "native_memory_no_mechanism");
        let escape = NativeMemory { config_files: vec![ConfigFile { path: "../x".into(), content: String::new() }], ..ok.clone() };
        assert_eq!(check_declaration(Some(&escape), false).unwrap_err().code, "native_memory_bad_path");
        let active = ProbeReport { version: "1.2.3".into(), memory_disabled: Some(false) };
        assert_eq!(check_probe(&ok, &active).unwrap_err().code, "native_memory_active");
        assert!(check_probe(&ok, &ProbeReport { version: "1.2.3".into(), memory_disabled: None }).is_ok());
    }

    #[test]
    fn grants_are_journaled_and_validated() {
        let journal = MemoryGuardJournal::default();
        let mut guard = WriteGuard::default();
        grant_docs(&mut guard, "node-a", "admin", &["work/docs"], &journal).unwrap();
        assert!(guard.docs_allow.contains("work/docs"));
        assert_eq!(journal.events().len(), 1);
        assert!(grant_docs(&mut guard, "node-a", "admin", &["elsewhere/docs"], &journal).is_err());
        assert_eq!(journal.events().len(), 1, "a refused grant leaves no trace in the guard");
    }

    fn rig() -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
        // The directory guard is returned first so that it outlives the test.
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path().join("ws");
        let home = dir.path().join("home");
        std::fs::create_dir_all(ws.join("work/docs")).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(ws.join("work/docs/guide.md"), "old").unwrap();
        std::fs::write(ws.join("work/main.rs"), "fn main() {}").unwrap();
        let root = dir.path().to_path_buf();
        (dir, ws, home, root)
    }

    fn begin(ws: &Path, home: &Path, q: &Path, allow: &[&str]) -> RunGuard {
        let guard = WriteGuard { docs_allow: allow.iter().map(|s| s.to_string()).collect(), ..WriteGuard::default() };
        RunGuard::begin(
            vec![
                WatchRoot { path: ws.to_path_buf(), kind: RootKind::Workspace },
                WatchRoot { path: home.to_path_buf(), kind: RootKind::Native },
            ],
            Some(0),
            guard,
            q.join("quarantine"),
            RunContext { node: "node-a".into(), session: "s1".into() },
        )
    }

    #[test]
    fn scanner_quarantines_and_restores() {
        let (_keep, ws, home, root) = rig();
        let journal = MemoryGuardJournal::default();
        let run = begin(&ws, &home, &root, &["work/docs"]);
        // Allowed: edit an existing allow-listed document, write code.
        std::fs::write(ws.join("work/docs/guide.md"), "edited").unwrap();
        std::fs::write(ws.join("work/main.rs"), "changed").unwrap();
        assert!(run.check(&journal).is_ok());
        assert!(journal.events().is_empty());
        // Not allowed: a new note, a new doc in the allow-listed folder, a native file.
        std::fs::write(ws.join("work/notes.md"), "remember this").unwrap();
        std::fs::write(ws.join("work/docs/new.md"), "new doc").unwrap();
        std::fs::create_dir_all(home.join(".claude/projects")).unwrap();
        std::fs::write(home.join(".claude/projects/m.json"), "{}").unwrap();
        let failure = run.check(&journal).unwrap_err();
        assert_eq!(failure.code, "memory_outside_scribe");
        let codes: Vec<_> = failure.violations.iter().map(|v| (v.code, v.path.as_str())).collect();
        assert!(codes.contains(&("new_note", "work/notes.md")), "{codes:?}");
        assert!(codes.contains(&("new_note", "work/docs/new.md")), "{codes:?}");
        assert!(codes.contains(&("new_native_memory", ".claude/projects/m.json")), "{codes:?}");
        assert!(!ws.join("work/notes.md").exists(), "moved out of the workspace");
        assert!(root.join("quarantine/s1").read_dir().unwrap().count() >= 3);
        let kinds: Vec<_> = journal.events().iter().map(|e| e.kind).collect();
        assert!(kinds.contains(&"memory_violation") && kinds.contains(&"run_failed"));
    }

    #[test]
    fn a_changed_document_outside_the_allow_list_is_restored() {
        let (_keep, ws, home, root) = rig();
        let journal = MemoryGuardJournal::default();
        let run = begin(&ws, &home, &root, &[]);
        std::fs::write(ws.join("work/docs/guide.md"), "now a memory").unwrap();
        let failure = run.check(&journal).unwrap_err();
        assert_eq!(failure.violations[0].code, "modified_note");
        assert_eq!(std::fs::read_to_string(ws.join("work/docs/guide.md")).unwrap(), "old");
    }

    #[test]
    fn build_caches_and_project_readmes_are_not_memory() {
        let (keep, ws, home, root) = rig();
        let session = ws.join("tmp/scribe-session-s1/home");
        std::fs::create_dir_all(session.join(".cargo/registry/src/index/foo")).unwrap();
        std::fs::write(session.join(".cargo/registry/src/index/foo/README.md"), "crate").unwrap();
        std::fs::create_dir_all(session.join(".rustup/toolchains/stable/share/doc/rust")).unwrap();
        std::fs::write(session.join(".rustup/toolchains/stable/share/doc/rust/guide.md"), "toolchain").unwrap();
        std::fs::create_dir_all(session.join(".npm/_cacache/content-v2/sha512")).unwrap();
        std::fs::write(session.join(".npm/_cacache/content-v2/sha512/entry.md"), "cache").unwrap();
        let journal = MemoryGuardJournal::default();
        let guard = WriteGuard::default();
        let run = RunGuard::begin(
            vec![
                WatchRoot { path: ws.clone(), kind: RootKind::Workspace },
                WatchRoot { path: session.clone(), kind: RootKind::Native },
            ],
            Some(0),
            guard,
            root.join("quarantine"),
            RunContext { node: "node-a".into(), session: "s1".into() },
        );
        std::fs::create_dir_all(ws.join("work/forge")).unwrap();
        std::fs::write(ws.join("work/forge/README.md"), "ordinary project doc").unwrap();
        std::fs::write(session.join(".cargo/registry/src/index/foo/lib.rs"), "fn f() {}").unwrap();
        std::fs::create_dir_all(home.join(".rustup/toolchains/stable/lib")).unwrap();
        std::fs::write(home.join(".rustup/toolchains/stable/lib/help.md"), "toolchain").unwrap();
        assert!(run.check(&journal).is_ok(), "build caches and README are not memory");
        assert!(journal.events().is_empty());
        // A real note in the work directory and a native memory file are still caught.
        let run = begin(&ws, &home, &root, &[]);
        std::fs::write(ws.join("work/forge/notes.md"), "remember").unwrap();
        std::fs::create_dir_all(session.join(".claude/projects")).unwrap();
        std::fs::write(session.join(".claude/projects/m.json"), "{}").unwrap();
        let failure = run.check(&journal).unwrap_err();
        let paths: Vec<&str> = failure.violations.iter().map(|v| v.path.as_str()).collect();
        assert!(paths.contains(&"work/forge/notes.md"), "{paths:?}");
        assert!(!paths.iter().any(|p| p.ends_with("README.md")), "{paths:?}");
        drop(keep);
    }

    #[test]
    fn renamed_and_disguised_notes_are_caught() {
        let (_keep, ws, home, root) = rig();
        let journal = MemoryGuardJournal::default();
        let run = begin(&ws, &home, &root, &[]);
        std::fs::write(ws.join("work/Note.MD"), "x").unwrap();
        std::fs::write(ws.join("work/MEMORY.txt"), "x").unwrap();
        std::fs::create_dir_all(ws.join("work/sub/memory")).unwrap();
        std::fs::write(ws.join("work/sub/memory/blob.bin"), "x").unwrap();
        std::os::unix::fs::symlink("/nonexistent", ws.join("work/link.md")).unwrap();
        let failure = run.check(&journal).unwrap_err();
        assert_eq!(failure.violations.len(), 4, "{:?}", failure.violations);
    }
}
