// SPDX-License-Identifier: AGPL-3.0-only
//! Detection of harnesses that are already on the machine, and the version probe.
//!
//! Detection looks for the program by name on the `PATH` of the server and in a
//! few folders of the server user where such programs usually go. It runs
//! `<program> --version` and nothing else: it reads no configuration and no
//! credential of those installations (the owner imports them explicitly).

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::files::{clip, scrub};

const PROBE_TIMEOUT: Duration = Duration::from_secs(20);

/// A clean environment for a probe: no inherited secrets, a throw-away home.
pub fn probe_command(executable: &Path, scratch: &Path) -> Command {
    let mut command = Command::new(executable);
    command
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_else(|_| "/usr/local/bin:/usr/bin:/bin".into()))
        .env("HOME", scratch)
        .env("TMPDIR", scratch)
        .env("XDG_CONFIG_HOME", scratch.join("config"))
        .env("XDG_DATA_HOME", scratch.join("data"))
        .env("XDG_CACHE_HOME", scratch.join("cache"))
        .env("XDG_STATE_HOME", scratch.join("state"))
        .env("NO_COLOR", "1")
        .env("PI_OFFLINE", "1")
        .env("PI_SKIP_VERSION_CHECK", "1")
        .env("PI_CODING_AGENT_DIR", scratch.join("pi"))
        .env("CLAUDE_CONFIG_DIR", scratch.join("claude"))
        .env("DISABLE_AUTOUPDATER", "1")
        .env("CODEX_HOME", scratch.join("codex"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

/// Run a command with a deadline and return its combined output (at most 16 KiB).
pub fn run_with_deadline(mut command: Command, deadline: Duration) -> Result<(bool, String), String> {
    let mut child = command.spawn().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => "the program was not found".to_string(),
        std::io::ErrorKind::PermissionDenied => "the program is not executable by the server user".to_string(),
        std::io::ErrorKind::ExecutableFileBusy => "busy".to_string(),
        _ => format!("the program could not be started ({})", e.kind()),
    })?;
    let mut stdout = child.stdout.take();
    let mut stderr = child.stderr.take();
    fn reader<R: Read + Send + 'static>(mut pipe: Option<R>) -> std::thread::JoinHandle<String> {
        std::thread::spawn(move || {
            let mut text = Vec::new();
            if let Some(pipe) = pipe.as_mut() {
                let _ = pipe.take(16 * 1024).read_to_end(&mut text);
            }
            String::from_utf8_lossy(&text).into_owned()
        })
    }
    let out = reader(stdout.take());
    let err = reader(stderr.take());
    let started = Instant::now();
    let success = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if started.elapsed() > deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("the program did not answer in time".into());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(25)),
            Err(e) => return Err(format!("waiting failed ({})", e.kind())),
        }
    };
    let mut text = out.join().unwrap_or_default();
    text.push_str(&err.join().unwrap_or_default());
    Ok((success, text))
}

/// `<executable> --version`, returning the first non-empty line.
pub fn probe_version(executable: &Path) -> Result<String, String> {
    let scratch = tempfile::Builder::new().prefix("scribe-probe-").tempdir().map_err(|e| e.to_string())?;
    // A file that was written a moment ago can be "busy" while another thread forks: try again.
    let mut attempt = 0;
    let (success, text) = loop {
        let mut command = probe_command(executable, scratch.path());
        command.arg("--version");
        match run_with_deadline(command, PROBE_TIMEOUT) {
            Err(why) if why == "busy" && attempt < 5 => {
                attempt += 1;
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(why) if why == "busy" => return Err("the program file stayed busy".into()),
            other => break other?,
        }
    };
    let line = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").to_string();
    if success && !line.is_empty() {
        Ok(clip(&scrub(&line), 200))
    } else if line.is_empty() {
        Err("it printed nothing and exited with an error".into())
    } else {
        Err(clip(&scrub(&line), 300))
    }
}

/// Node.js version on the `PATH`, when there is one (`v22.19.0`).
pub fn node_version() -> Option<String> {
    probe_version(&find_program("node")?).ok()
}

/// Whether a `node` version string satisfies `>=major.minor.patch`.
pub fn node_satisfies(found: &str, range: &str) -> bool {
    use super::super::provider::cli::version::Version;
    let (Some(found), Some(min)) = (Version::find(found), Version::parse(range.trim_start_matches(">="))) else {
        return false;
    };
    found >= min
}

/// Folders of the server user where command line tools usually go.
pub fn known_dirs(home: Option<&Path>) -> Vec<PathBuf> {
    let Some(home) = home else { return Vec::new() };
    [".local/bin", ".npm-global/bin", ".bun/bin", ".volta/bin", ".opencode/bin", ".claude/local"]
        .iter()
        .map(|d| home.join(d))
        .collect()
}

fn executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// First match of a program name on the `PATH`, then in the known folders.
pub fn find_program(name: &str) -> Option<PathBuf> {
    find_program_in(name, &std::env::var("PATH").unwrap_or_default(), std::env::var_os("HOME").map(PathBuf::from).as_deref())
}

pub fn find_program_in(name: &str, path_var: &str, home: Option<&Path>) -> Option<PathBuf> {
    path_var
        .split(':')
        .filter(|d| !d.is_empty() && Path::new(d).is_absolute())
        .map(PathBuf::from)
        .chain(known_dirs(home))
        .map(|d| d.join(name))
        .find(|p| executable_file(p))
}

#[derive(Debug, Clone)]
pub struct Found {
    pub path: PathBuf,
    /// The line `--version` printed, or why it could not be read.
    pub version: Result<String, String>,
}

/// Look for a program already installed and read its version.
pub fn detect(program: &str) -> Option<Found> {
    let path = find_program(program)?;
    let version = probe_version(&path);
    Some(Found { path, version })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    #[test]
    fn a_program_is_found_and_its_version_read_without_leaking_the_environment() {
        let dir = tempfile::tempdir().unwrap();
        let tool = script(dir.path(), "tool", "echo \"tool 3.2.1\"; echo \"secret=$SECRET_FROM_PARENT home=$HOME\" >&2");
        std::env::set_var("SECRET_FROM_PARENT", "hunter2");
        assert_eq!(probe_version(&tool).unwrap(), "tool 3.2.1");
        let (_, text) = run_with_deadline(probe_command(&tool, dir.path()), Duration::from_secs(5)).unwrap();
        assert!(!text.contains("hunter2"), "the probe environment is clean");
        let found = find_program_in("tool", &dir.path().to_string_lossy(), None).unwrap();
        assert_eq!(found, tool);
        assert!(find_program_in("missing", &dir.path().to_string_lossy(), None).is_none());
    }

    #[test]
    fn failures_are_told_apart() {
        let dir = tempfile::tempdir().unwrap();
        let broken = script(dir.path(), "broken", "echo 'Error: node is too old' >&2; exit 3");
        assert_eq!(probe_version(&broken).unwrap_err(), "Error: node is too old");
        let silent = script(dir.path(), "silent", "exit 1");
        assert!(probe_version(&silent).unwrap_err().contains("printed nothing"));
        assert!(probe_version(&dir.path().join("nope")).unwrap_err().contains("not found"));
        let slow = script(dir.path(), "slow", "sleep 30");
        let scratch = tempfile::tempdir().unwrap();
        // A script written a moment ago can be "busy" while another test forks: not the case under test.
        let (err, elapsed) = loop {
            let started = Instant::now();
            let err = run_with_deadline(probe_command(&slow, scratch.path()), Duration::from_millis(300)).unwrap_err();
            if err != "busy" {
                break (err, started.elapsed());
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        assert!(err.contains("in time"), "unexpected error: {err}");
        assert!(elapsed < Duration::from_secs(5), "the deadline took {elapsed:?}");
    }

    #[test]
    fn node_ranges() {
        assert!(node_satisfies("v22.19.0", ">=22.19.0"));
        assert!(node_satisfies("v26.15.1", ">=22.19.0"));
        assert!(!node_satisfies("v22.18.9", ">=22.19.0"));
        assert!(!node_satisfies("nonsense", ">=22.19.0"));
    }
}
