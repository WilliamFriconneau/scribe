// SPDX-License-Identifier: AGPL-3.0-only
//! Guided subscription sign-in: run the harness's own login in a controlled child
//! process and relay what the owner needs (the address to open, a device code,
//! a box for a pasted code) to the browser.
//!
//! The token is never seen here. The CLI writes it into the account directory
//! (`CLAUDE_CONFIG_DIR` or `CODEX_HOME`), which is the only place it exists. What
//! this module relays is the CLI's output after [`scrub`](super::files::scrub), cut
//! to a few lines, and only the address and the code are picked out of it.
//!
//! Commands, from the vendors' documentation (read 2026-12-30):
//! - Claude Code: `claude auth login` (<https://code.claude.com/docs/en/authentication>:
//!   "Paste code here if prompted", "Login successful"); `CLAUDE_CONFIG_DIR` selects the
//!   configuration directory and its `.credentials.json`.
//! - Codex: `codex login --device-auth` (<https://developers.openai.com/codex/auth>);
//!   `CODEX_HOME` and `cli_auth_credentials_store = "file"` keep `auth.json` in the directory.
//!   The documentation does not show what the device flow prints: the parser looks for an
//!   address and a code of the usual shape and falls back to showing the lines.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::files::{clip, scrub};

const DEADLINE: Duration = Duration::from_secs(15 * 60);
const MAX_LINES: usize = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Started, nothing to show yet.
    Starting,
    /// The owner has to open the address (and enter the code, or paste one back).
    Waiting,
    Succeeded,
    Failed,
    Cancelled,
}

impl Status {
    pub fn word(self) -> &'static str {
        match self {
            Status::Starting => "starting",
            Status::Waiting => "waiting",
            Status::Succeeded => "succeeded",
            Status::Failed => "failed",
            Status::Cancelled => "cancelled",
        }
    }
}

#[derive(Debug, Clone)]
pub struct LoginState {
    pub status: Status,
    pub url: Option<String>,
    pub device_code: Option<String>,
    /// The CLI asks for a code pasted back (Claude Code).
    pub wants_code: bool,
    pub lines: Vec<String>,
    pub message: Option<String>,
}

pub struct Login {
    pub id: String,
    pub account: String,
    pub kind: String,
    pub scribe_account: String,
    pub command_line: String,
    state: Mutex<LoginState>,
    stdin: Mutex<Option<ChildStdin>>,
    child: Mutex<Option<Child>>,
    cancelled: std::sync::atomic::AtomicBool,
}

/// Remove terminal escape sequences.
pub fn strip_ansi(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for n in chars.by_ref() {
                    if n.is_ascii_alphabetic() {
                        break;
                    }
                }
            } else if chars.peek() == Some(&']') {
                for n in chars.by_ref() {
                    if n == '\u{7}' {
                        break;
                    }
                }
            }
        } else if !c.is_control() || c == '\t' {
            out.push(c);
        }
    }
    out
}

/// The first `https://` address in a line.
pub fn find_url(line: &str) -> Option<String> {
    let start = line.find("https://")?;
    let url: String = line[start..].chars().take_while(|c| !c.is_whitespace() && !matches!(c, '"' | '\'' | '<' | '>' | ')')).collect();
    let parsed = url::Url::parse(&url).ok()?;
    (parsed.host_str().is_some() && url.len() <= 2000).then_some(url)
}

/// A device code of the usual shape: two groups of letters and digits, such as `ABCD-1234`.
pub fn find_code(line: &str) -> Option<String> {
    line.split(|c: char| c.is_whitespace() || c == ':' || c == ',').find_map(|word| {
        let (a, b) = word.split_once('-')?;
        let ok = |s: &str, min: usize, max: usize| (min..=max).contains(&s.len()) && s.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit());
        (ok(a, 3, 6) && ok(b, 3, 8) && word.chars().any(|c| c.is_ascii_digit()) && !word.contains("--")).then(|| word.to_string())
    })
}

fn wants_code(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    lower.contains("paste code") || lower.contains("paste the code") || lower.contains("enter the code") && lower.contains("paste")
}

impl Login {
    pub fn snapshot(&self) -> LoginState {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn update(&self, f: impl FnOnce(&mut LoginState)) {
        f(&mut self.state.lock().unwrap_or_else(|e| e.into_inner()));
    }

    fn feed(&self, raw: &str) {
        let line = clip(&scrub(&strip_ansi(raw)), 300);
        if line.trim().is_empty() {
            return;
        }
        self.update(|s| {
            if s.url.is_none() {
                s.url = find_url(&line);
            }
            if s.device_code.is_none() && s.url.is_some() {
                s.device_code = find_code(&line);
            }
            if wants_code(&line) {
                s.wants_code = true;
            }
            if s.status == Status::Starting && (s.url.is_some() || s.wants_code) {
                s.status = Status::Waiting;
            }
            if s.lines.len() >= MAX_LINES {
                s.lines.remove(0);
            }
            s.lines.push(line);
        });
    }

    /// Hand a code that the owner copied from the vendor's page to the CLI.
    pub fn send_code(&self, code: &str) -> Result<(), &'static str> {
        let code = code.trim();
        if code.is_empty() || code.len() > 512 || code.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err("invalid_code");
        }
        let mut guard = self.stdin.lock().unwrap_or_else(|e| e.into_inner());
        let stdin = guard.as_mut().ok_or("not_running")?;
        stdin.write_all(code.as_bytes()).and_then(|()| stdin.write_all(b"\n")).and_then(|()| stdin.flush()).map_err(|_| "not_running")
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, std::sync::atomic::Ordering::SeqCst);
        if let Some(child) = self.child.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            // The program runs in its own process group: stop whatever it started too.
            if let Some(pid) = rustix::process::Pid::from_raw(child.id() as i32) {
                let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
            }
            let _ = child.kill();
        }
    }
}

/// What to run for a kind: arguments and the environment variable that points at the account directory.
pub fn plan_for(kind: &str) -> Option<(&'static [&'static str], &'static str)> {
    match kind {
        "claude" => Some((&["auth", "login"], "CLAUDE_CONFIG_DIR")),
        "codex" => Some((&["login", "--device-auth"], "CODEX_HOME")),
        _ => None,
    }
}

#[derive(Default)]
pub struct Logins {
    sessions: Mutex<HashMap<String, Arc<Login>>>,
}

impl Logins {
    pub fn get(&self, id: &str) -> Option<Arc<Login>> {
        self.sessions.lock().unwrap_or_else(|e| e.into_inner()).get(id).cloned()
    }

    /// Start the CLI's login for an account directory. `credential` is the file the
    /// login must create for the sign-in to count as done.
    pub fn start(
        &self,
        scribe_account: &str,
        account: &str,
        kind: &str,
        executable: &Path,
        account_dir: &Path,
        credential: &str,
    ) -> Result<Arc<Login>, String> {
        let (args, dir_var) = plan_for(kind).ok_or("this harness has no guided sign-in")?;
        let mut map = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        if map.values().any(|l| l.account == account && l.scribe_account == scribe_account && matches!(l.snapshot().status, Status::Starting | Status::Waiting)) {
            return Err("a sign-in for this account is already running".into());
        }
        if map.len() > 20 {
            map.retain(|_, l| matches!(l.snapshot().status, Status::Starting | Status::Waiting));
        }
        if kind == "codex" {
            // Keep the credentials in `auth.json` of the account directory, not in an OS keyring.
            super::files::write_with_mode(&account_dir.join("config.toml"), b"cli_auth_credentials_store = \"file\"\n", 0o600).map_err(|e| e.to_string())?;
        }
        let scratch = tempfile::Builder::new().prefix("scribe-login-").tempdir().map_err(|e| e.to_string())?;
        let mut command = Command::new(executable);
        command
            .args(args)
            .env_clear()
            .env("PATH", std::env::var("PATH").unwrap_or_else(|_| "/usr/local/bin:/usr/bin:/bin".into()))
            .env("HOME", scratch.path())
            .env("TMPDIR", scratch.path())
            .env("XDG_CONFIG_HOME", scratch.path().join("config"))
            .env("XDG_DATA_HOME", scratch.path().join("data"))
            .env("XDG_CACHE_HOME", scratch.path().join("cache"))
            .env("NO_COLOR", "1")
            .env("BROWSER", "true")
            .env("DISABLE_AUTOUPDATER", "1")
            .env(dir_var, account_dir)
            .process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => "the program was not found".to_string(),
            _ => format!("the program could not be started ({})", e.kind()),
        })?;
        let login = Arc::new(Login {
            id: uuid::Uuid::new_v4().simple().to_string(),
            account: account.into(),
            kind: kind.into(),
            scribe_account: scribe_account.into(),
            command_line: format!("{} {}", executable.display(), args.join(" ")),
            state: Mutex::new(LoginState { status: Status::Starting, url: None, device_code: None, wants_code: false, lines: Vec::new(), message: None }),
            stdin: Mutex::new(child.stdin.take()),
            child: Mutex::new(None),
            cancelled: std::sync::atomic::AtomicBool::new(false),
        });
        let mut readers = Vec::new();
        if let Some(out) = child.stdout.take() {
            readers.push(reader(login.clone(), out));
        }
        if let Some(err) = child.stderr.take() {
            readers.push(reader(login.clone(), err));
        }
        *login.child.lock().unwrap_or_else(|e| e.into_inner()) = Some(child);
        map.insert(login.id.clone(), login.clone());
        drop(map);
        let waiter = login.clone();
        let credential: PathBuf = account_dir.join(credential);
        std::thread::spawn(move || {
            let started = Instant::now();
            let success = loop {
                let status = waiter.child.lock().unwrap_or_else(|e| e.into_inner()).as_mut().map(|c| c.try_wait());
                match status {
                    Some(Ok(Some(status))) => break status.success(),
                    Some(Ok(None)) if started.elapsed() > DEADLINE => {
                        waiter.cancel();
                        waiter.update(|s| s.message = Some("timeout".into()));
                        break false;
                    }
                    Some(Ok(None)) => std::thread::sleep(Duration::from_millis(100)),
                    _ => break false,
                }
            };
            // Give the readers a moment to deliver the last lines; a program that left a
            // child holding the pipes open must not hold the sign-in open too.
            let wait = Instant::now();
            while readers.iter().any(|r| !r.is_finished()) && wait.elapsed() < Duration::from_secs(2) {
                std::thread::sleep(Duration::from_millis(20));
            }
            *waiter.stdin.lock().unwrap_or_else(|e| e.into_inner()) = None;
            let done = success && credential.is_file();
            let cancelled = waiter.cancelled.load(std::sync::atomic::Ordering::SeqCst);
            waiter.update(|s| {
                s.status = if cancelled && !done { Status::Cancelled } else if done { Status::Succeeded } else { Status::Failed };
                if s.status == Status::Failed && s.message.is_none() {
                    s.message = Some(if success { "no_credentials".into() } else { "exited".into() });
                }
            });
            drop(scratch);
        });
        Ok(login)
    }
}

fn reader(login: Arc<Login>, pipe: impl Read + Send + 'static) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        for line in BufReader::new(pipe.take(1 << 20)).split(b'\n').map_while(Result::ok) {
            login.feed(&String::from_utf8_lossy(&line));
        }
    })
}


#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn fake(dir: &Path, body: &str) -> PathBuf {
        let path = dir.join("fake-cli");
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn wait(login: &Login, f: impl Fn(&LoginState) -> bool) -> LoginState {
        for _ in 0..200 {
            let s = login.snapshot();
            if f(&s) {
                return s;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("timed out: {:?}", login.snapshot());
    }

    #[test]
    fn the_address_and_the_device_code_are_picked_out_of_the_output() {
        assert_eq!(find_url(&strip_ansi("Open \u{1b}[1mhttps://auth.example.test/device?x=1\u{1b}[0m now")).unwrap(), "https://auth.example.test/device?x=1");
        assert!(find_url("http://insecure.test/x").is_none());
        assert_eq!(find_code("Enter this one-time code: ABCD-12345").as_deref(), Some("ABCD-12345"));
        assert!(find_code("a well-known fact").is_none());
        assert!(wants_code("Paste code here if prompted >"));
    }

    #[test]
    fn claude_style_login_relays_the_url_takes_a_code_and_ends_with_a_credential_file() {
        let dir = tempfile::tempdir().unwrap();
        let account = dir.path().join("acc");
        std::fs::create_dir(&account).unwrap();
        let exe = fake(dir.path(), "echo 'Open https://claude.example.test/oauth?state=zzz to sign in'; echo 'Paste code here if prompted >'; read code; if [ \"$code\" = \"GOODCODE\" ]; then echo '{}' > \"$CLAUDE_CONFIG_DIR/.credentials.json\"; echo 'Login successful'; exit 0; fi; exit 2");
        let logins = Logins::default();
        let login = logins.start("owner", "main", "claude", &exe, &account, ".credentials.json").unwrap();
        let waiting = wait(&login, |s| s.wants_code && s.url.is_some());
        assert_eq!(waiting.status, Status::Waiting);
        assert_eq!(waiting.url.as_deref(), Some("https://claude.example.test/oauth?state=zzz"));
        assert!(logins.start("owner", "main", "claude", &exe, &account, ".credentials.json").is_err(), "one sign-in at a time");
        assert_eq!(login.send_code("bad code").unwrap_err(), "invalid_code");
        login.send_code("GOODCODE").unwrap();
        let done = wait(&login, |s| s.status == Status::Succeeded);
        assert!(done.lines.iter().any(|l| l.contains("Login successful")));
        assert!(account.join(".credentials.json").is_file());
    }

    #[test]
    fn codex_style_device_flow_and_failures_and_cancel() {
        let dir = tempfile::tempdir().unwrap();
        let account = dir.path().join("acc");
        std::fs::create_dir(&account).unwrap();
        let exe = fake(dir.path(), "echo 'Go to https://device.example.test/codex'; echo 'Code: WXYZ-98765'; sleep 0.3; echo '{}' > \"$CODEX_HOME/auth.json\"; exit 0");
        let logins = Logins::default();
        let login = logins.start("owner", "gpt", "codex", &exe, &account, "auth.json").unwrap();
        let s = wait(&login, |s| s.device_code.is_some());
        assert_eq!(s.device_code.as_deref(), Some("WXYZ-98765"));
        wait(&login, |s| s.status == Status::Succeeded);
        assert_eq!(std::fs::read_to_string(account.join("config.toml")).unwrap(), "cli_auth_credentials_store = \"file\"\n");

        let failing = fake(dir.path(), "echo 'Error: sign-in was refused'; exit 1");
        let failed = logins.start("owner", "gpt2", "codex", &failing, &account, "nothing.json").unwrap();
        let s = wait(&failed, |s| s.status == Status::Failed);
        assert!(s.lines.iter().any(|l| l.contains("refused")));

        let hang = fake(dir.path(), "echo 'https://a.example.test/x'; sleep 30");
        let hanging = logins.start("owner", "gpt3", "codex", &hang, &account, "auth.json").unwrap();
        wait(&hanging, |s| s.url.is_some());
        hanging.cancel();
        wait(&hanging, |s| s.status == Status::Cancelled);
        assert!(logins.start("owner", "x", "pi", &exe, &account, "auth.json").is_err());
    }

    #[test]
    fn output_that_looks_like_a_token_is_not_relayed() {
        let dir = tempfile::tempdir().unwrap();
        let account = dir.path().join("acc");
        std::fs::create_dir(&account).unwrap();
        let script = format!("echo 'token {}-ant-oat01-abcdefghijklmnopqrstuvwxyz0123456789'; echo 'https://a.example.test/x'; sleep 0.2; exit 1", "sk");
        let exe = fake(dir.path(), &script);
        let logins = Logins::default();
        let login = logins.start("o", "a", "claude", &exe, &account, ".credentials.json").unwrap();
        let s = wait(&login, |s| s.status == Status::Failed);
        assert!(s.lines.iter().all(|l| !l.contains("sk-ant")), "{:?}", s.lines);
    }
}
