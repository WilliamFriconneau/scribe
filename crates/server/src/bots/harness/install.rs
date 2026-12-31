// SPDX-License-Identifier: AGPL-3.0-only
//! The installer: plan, confirm, download, verify, unpack, activate.
//!
//! No program runs while a harness is installed. The installer reads the lock
//! file of a pinned version (the integrity of every package of the tree) and, for
//! each package of the platform, downloads the tarball over HTTPS from the
//! registry host, checks its sha512 against the lock before anything is unpacked,
//! and unpacks regular files and directories only, under a staging directory that
//! the server user owns. The staging directory is renamed into place at the end.
//! Install scripts are never run: the catalogue names the executable of each
//! platform directly, so a package that needs a script to link its binary still works.
//! The only program started is the harness itself, with `--version`, after the
//! files are in place and verified.

use base64::Engine;
use sha2::{Digest, Sha512};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::catalogue::{HarnessDef, Package, VersionDef, REGISTRY_HOST};
use super::files::{clip, make_dir, scrub, write_with_mode};
use super::layout::{free_bytes, Home};

/// Largest tarball and largest unpacked tree accepted, in bytes.
const MAX_TARBALL: u64 = 700 * 1024 * 1024;
const MAX_UNPACKED: u64 = 3 * 1024 * 1024 * 1024;
const MAX_FILE: u64 = 1024 * 1024 * 1024;
const MAX_LOG_LINES: usize = 400;

/// What starts the program to read its version (a fake in tests).
pub type ProbeFn = Arc<dyn Fn(&Path) -> Result<String, String> + Send + Sync>;

/// A refusal with a stable code, shown to the owner in plain words by the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub code: &'static str,
    pub message: String,
}

fn refuse(code: &'static str, message: impl Into<String>) -> Refusal {
    Refusal { code, message: message.into() }
}

/// Where tarballs come from. Production: the registry host over HTTPS. Tests
/// point `base` at a local fake registry; the environment cannot do that.
#[derive(Debug, Clone, Default)]
pub struct Source {
    pub base: Option<String>,
}

impl Source {
    fn url_for(&self, resolved: &str) -> Result<String, Refusal> {
        let parsed = url::Url::parse(resolved).map_err(|_| refuse("bad_source", "A download address is not valid."))?;
        if parsed.scheme() != "https" || parsed.host_str() != Some(REGISTRY_HOST) {
            return Err(refuse("bad_source", "A download does not come from the package registry over HTTPS."));
        }
        match &self.base {
            None => Ok(resolved.to_string()),
            Some(base) => Ok(format!("{}{}", base.trim_end_matches('/'), parsed.path())),
        }
    }
}

/// What the owner is shown before the click, and what the confirmation must echo.
#[derive(Debug, Clone)]
pub struct Plan {
    pub harness: String,
    pub name: String,
    pub version: String,
    pub platform: String,
    pub published_at: String,
    pub age_days: i64,
    pub license: String,
    pub repository: String,
    pub packages: Vec<Package>,
    pub download_bytes: u64,
    pub root_integrity: String,
    pub destination: PathBuf,
    pub needs_node: Option<String>,
    /// Everything that will happen, in order, in plain words.
    pub steps: Vec<String>,
    /// Hash of the lines above: the confirmation has to quote it.
    pub plan_id: String,
}

pub fn plan(
    harness: &HarnessDef,
    version: &VersionDef,
    platform: Option<&str>,
    home: &Home,
    min_age_days: i64,
    now: i64,
) -> Result<Plan, Refusal> {
    let platform = platform.ok_or_else(|| refuse("unsupported_platform", "There is no installer for this machine (Linux x86-64 and arm64 only)."))?;
    let age = version.age_days(now).ok_or_else(|| refuse("catalogue", "The publication date of this version is unknown."))?;
    if age < min_age_days {
        return Err(refuse("too_young", format!("This version was published {age} days ago; versions younger than {min_age_days} days are not offered.")));
    }
    if !super::layout::plain_version(&version.version) {
        return Err(refuse("catalogue", "The version string is not usable as a directory name."));
    }
    if home.version_dir(&harness.id, &version.version).exists() {
        return Err(refuse("already_installed", "This version is already installed."));
    }
    let packages = version.packages(platform).map_err(|e| refuse("catalogue", e))?;
    let size = version.sizes.get(platform).ok_or_else(|| refuse("unsupported_platform", "No installer for this platform."))?;
    let destination = home.version_dir(&harness.id, &version.version);
    let mut steps = vec![
        format!("Check that {} of free space is available.", human(size.bytes.saturating_mul(3))),
        format!("Download {} package(s) over HTTPS from {REGISTRY_HOST}, {} in total.", packages.len(), human(size.bytes)),
        "Check the sha512 integrity of each package against the pinned value before unpacking it.".to_string(),
        "Unpack regular files only (no links, no device files) into a staging folder owned by the server user. No install script runs.".to_string(),
    ];
    steps.push(format!("Run `<executable> --version` once to confirm that the program starts, then move the staging folder to {}.", destination.display()));
    steps.push("Make this version the current one; the previous version stays available for a rollback.".to_string());
    let mut hasher = sha2::Sha256::new();
    for part in [harness.id.as_str(), version.version.as_str(), platform] {
        hasher.update(part.as_bytes());
        hasher.update([0]);
    }
    for package in &packages {
        for part in [&package.path, &package.url, &package.integrity] {
            hasher.update(part.as_bytes());
            hasher.update([0]);
        }
    }
    let plan_id = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>();
    Ok(Plan {
        harness: harness.id.clone(),
        name: harness.name.clone(),
        version: version.version.clone(),
        platform: platform.to_string(),
        published_at: version.published_at.clone(),
        age_days: age,
        license: harness.license.clone(),
        repository: harness.repository.clone(),
        packages,
        download_bytes: size.bytes,
        root_integrity: version.integrity.clone(),
        destination,
        needs_node: harness.needs_node.clone(),
        steps,
        plan_id,
    })
}

fn human(bytes: u64) -> String {
    let mb = bytes as f64 / 1_000_000.0;
    if mb >= 1000.0 {
        format!("{:.1} GB", mb / 1000.0)
    } else if mb >= 1.0 {
        format!("{mb:.1} MB")
    } else {
        format!("{} KB", bytes.div_ceil(1000))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Running,
    Done,
    Failed,
    Cancelled,
}

impl Status {
    pub fn word(self) -> &'static str {
        match self {
            Status::Running => "running",
            Status::Done => "done",
            Status::Failed => "failed",
            Status::Cancelled => "cancelled",
        }
    }
}

#[derive(Debug, Clone)]
pub struct JobState {
    pub status: Status,
    /// `prepare`, `download`, `verify`, `unpack`, `probe`, `activate`.
    pub stage: &'static str,
    pub done_bytes: u64,
    pub total_bytes: u64,
    pub package_index: usize,
    pub package_total: usize,
    pub log: Vec<String>,
    pub error: Option<Refusal>,
    /// Version reported by the program at the end.
    pub probed: Option<String>,
}

pub struct Job {
    pub id: String,
    pub harness: String,
    pub version: String,
    pub account: String,
    state: Mutex<JobState>,
    cancel: AtomicBool,
}

impl Job {
    fn new(plan: &Plan, account: &str) -> Arc<Job> {
        Arc::new(Job {
            id: uuid::Uuid::new_v4().simple().to_string(),
            harness: plan.harness.clone(),
            version: plan.version.clone(),
            account: account.to_string(),
            state: Mutex::new(JobState {
                status: Status::Running,
                stage: "prepare",
                done_bytes: 0,
                total_bytes: plan.download_bytes,
                package_index: 0,
                package_total: plan.packages.len(),
                log: Vec::new(),
                error: None,
                probed: None,
            }),
            cancel: AtomicBool::new(false),
        })
    }

    pub fn snapshot(&self) -> JobState {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn request_cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    fn update(&self, f: impl FnOnce(&mut JobState)) {
        f(&mut self.state.lock().unwrap_or_else(|e| e.into_inner()));
    }

    fn log(&self, line: impl AsRef<str>) {
        let line = clip(&scrub(line.as_ref()), 300);
        self.update(|s| {
            if s.log.len() >= MAX_LOG_LINES {
                s.log.remove(0);
            }
            s.log.push(line);
        });
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }
}

/// Running and finished installs of this server process.
#[derive(Default)]
pub struct Installer {
    jobs: Mutex<HashMap<String, Arc<Job>>>,
}

impl Installer {
    pub fn job(&self, id: &str) -> Option<Arc<Job>> {
        self.jobs.lock().unwrap_or_else(|e| e.into_inner()).get(id).cloned()
    }

    /// The running job of a harness, if any.
    pub fn running(&self, harness: &str) -> Option<Arc<Job>> {
        self.jobs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .find(|j| j.harness == harness && j.snapshot().status == Status::Running)
            .cloned()
    }

    /// Start an install on a blocking thread. One install per harness at a time.
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        self: &Arc<Self>,
        plan: Plan,
        def: &HarnessDef,
        home: Home,
        source: Source,
        account: &str,
        probe: ProbeFn,
        now: fn() -> i64,
    ) -> Result<Arc<Job>, Refusal> {
        let mut jobs = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
        if jobs.values().any(|j| j.harness == plan.harness && j.snapshot().status == Status::Running) {
            return Err(refuse("busy", "An installation of this harness is already running."));
        }
        // Old finished jobs are forgotten; the log of the last few stays for the screen.
        if jobs.len() > 20 {
            jobs.retain(|_, j| j.snapshot().status == Status::Running);
        }
        let job = Job::new(&plan, account);
        jobs.insert(job.id.clone(), job.clone());
        drop(jobs);
        let executables = def.executables.get(&plan.platform).cloned().unwrap_or_default();
        let worker = job.clone();
        std::thread::spawn(move || {
            let outcome = run(&worker, &plan, &home, &source, &executables, probe.as_ref(), now());
            match outcome {
                Ok(()) => worker.update(|s| {
                    s.status = Status::Done;
                    s.stage = "activate";
                }),
                Err(refusal) if refusal.code == "cancelled" => {
                    worker.log("Cancelled; nothing was changed.");
                    worker.update(|s| s.status = Status::Cancelled);
                }
                Err(refusal) => {
                    worker.log(format!("Failed: {}", refusal.message));
                    worker.update(|s| {
                        s.status = Status::Failed;
                        s.error = Some(refusal);
                    });
                }
            }
        });
        Ok(job)
    }
}

fn run(
    job: &Job,
    plan: &Plan,
    home: &Home,
    source: &Source,
    executables: &[String],
    probe: &(dyn Fn(&Path) -> Result<String, String> + Send + Sync),
    now: i64,
) -> Result<(), Refusal> {
    let io = |e: std::io::Error| refuse("io", format!("A file operation failed: {e}"));
    home.ensure(&plan.harness).map_err(io)?;
    let staging = home.dir(&plan.harness).join(format!(".staging-{}", job.id));
    let result = (|| {
        make_dir(&staging, 0o755).map_err(io)?;
        let need = plan.download_bytes.saturating_mul(3);
        if let Some(free) = free_bytes(&staging) {
            if free < need {
                return Err(refuse("disk_space", format!("Not enough free space: {free} bytes available, {need} needed.")));
            }
        }
        job.log(format!("Installing {} {} for {} into {}", plan.name, plan.version, plan.platform, plan.destination.display()));
        let downloads = staging.join(".downloads");
        make_dir(&downloads, 0o700).map_err(io)?;
        let mut unpacked = 0u64;
        for (index, package) in plan.packages.iter().enumerate() {
            if job.cancelled() {
                return Err(refuse("cancelled", "Cancelled."));
            }
            job.update(|s| {
                s.package_index = index + 1;
                s.stage = "download";
            });
            let url = source.url_for(&package.url)?;
            job.log(format!("GET {} ({} {})", package.url, package.name, package.version));
            let file = downloads.join(format!("{index}.tgz"));
            fetch(job, &url, &file, &package.integrity, source.base.is_none())?;
            job.log(format!("sha512 verified for {}", package.name));
            job.update(|s| s.stage = "unpack");
            let target = staging.join(&package.path);
            unpacked += unpack(&file, &target, MAX_UNPACKED.saturating_sub(unpacked))?;
            std::fs::remove_file(&file).map_err(io)?;
        }
        job.update(|s| s.stage = "probe");
        let executable = executables
            .iter()
            .map(|rel| staging.join(rel))
            .find(|p| p.is_file())
            .ok_or_else(|| refuse("no_executable", "The package was verified and unpacked but holds no program for this platform."))?;
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).map_err(io)?;
        job.log(format!("Run: {} --version", executable.display()));
        let version = probe(&executable).map_err(|why| refuse("probe_failed", format!("The program was installed but does not start: {}", clip(&scrub(&why), 400))))?;
        job.log(format!("The program says: {}", clip(&scrub(&version), 120)));
        job.update(|s| s.probed = Some(version.clone()));
        let record = serde_json::json!({
            "harness": plan.harness, "version": plan.version, "platform": plan.platform,
            "root_integrity": plan.root_integrity, "installed_at": now, "probed": version,
            "packages": plan.packages.iter().map(|p| serde_json::json!({"path": p.path, "version": p.version, "integrity": p.integrity})).collect::<Vec<_>>(),
        });
        write_with_mode(&staging.join("install.json"), serde_json::to_string_pretty(&record).unwrap_or_default().as_bytes(), 0o644).map_err(io)?;
        let _ = std::fs::remove_dir_all(&downloads);
        if job.cancelled() {
            return Err(refuse("cancelled", "Cancelled."));
        }
        if plan.destination.exists() {
            return Err(refuse("already_installed", "This version appeared while installing."));
        }
        std::fs::rename(&staging, &plan.destination).map_err(io)?;
        job.update(|s| s.stage = "activate");
        home.activate(&plan.harness, &plan.version, now, "installed").map_err(io)?;
        job.log("Done: this version is now the current one.");
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    result
}

/// Download to a file, hashing as the bytes arrive; the file is deleted on any failure.
fn fetch(job: &Job, url: &str, file: &Path, integrity: &str, https_only: bool) -> Result<(), Refusal> {
    let expected = integrity
        .strip_prefix("sha512-")
        .and_then(|b64| base64::engine::general_purpose::STANDARD.decode(b64).ok())
        .ok_or_else(|| refuse("catalogue", "A pinned integrity value is not sha512."))?;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .https_only(https_only)
        .max_redirects(0)
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_body(Some(Duration::from_secs(60)))
        .timeout_global(Some(Duration::from_secs(3600)))
        .build()
        .into();
    let response = agent.get(url).call().map_err(|e| match e {
        ureq::Error::StatusCode(code) => refuse("download_failed", format!("The registry answered HTTP {code}.")),
        _ => refuse("download_failed", "The registry cannot be reached."),
    })?;
    let mut reader = response.into_body().into_reader();
    let mut out = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(file).map_err(|e| refuse("io", e.to_string()))?;
    let mut hasher = Sha512::new();
    let mut buffer = vec![0u8; 256 * 1024];
    let mut size = 0u64;
    let outcome = (|| loop {
        if job.cancelled() {
            return Err(refuse("cancelled", "Cancelled."));
        }
        let n = reader.read(&mut buffer).map_err(|_| refuse("download_failed", "The download stalled or was cut."))?;
        if n == 0 {
            return Ok(());
        }
        size += n as u64;
        if size > MAX_TARBALL {
            return Err(refuse("too_large", "A package is larger than the limit."));
        }
        hasher.update(&buffer[..n]);
        out.write_all(&buffer[..n]).map_err(|e| refuse("io", e.to_string()))?;
        job.update(|s| s.done_bytes += n as u64);
    })();
    drop(out);
    let verdict = outcome.and_then(|()| {
        job.update(|s| s.stage = "verify");
        if hasher.finalize().as_slice() == expected.as_slice() {
            Ok(())
        } else {
            Err(refuse("integrity_mismatch", "A downloaded package does not match its pinned integrity value. Nothing was installed."))
        }
    });
    if verdict.is_err() {
        let _ = std::fs::remove_file(file);
    }
    verdict
}

/// Unpack a npm tarball under `target`. Like npm, the single top folder is
/// dropped whatever its name (`package/` usually, `node/` for `@types/node`); a
/// tarball with more than one is refused. Only regular files and directories;
/// paths are checked component by component.
pub fn unpack(tarball: &Path, target: &Path, budget: u64) -> Result<u64, Refusal> {
    let io = |e: std::io::Error| refuse("io", format!("Unpacking failed: {e}"));
    let file = std::fs::File::open(tarball).map_err(io)?;
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(file));
    make_dir(target, 0o755).map_err(io)?;
    let mut total = 0u64;
    let mut top: Option<std::ffi::OsString> = None;
    for entry in archive.entries().map_err(io)? {
        let mut entry = entry.map_err(io)?;
        let kind = entry.header().entry_type();
        if kind.is_pax_global_extensions() || kind.is_pax_local_extensions() || kind.is_gnu_longname() || kind.is_gnu_longlink() {
            continue;
        }
        let path = entry.path().map_err(io)?.into_owned();
        let mut parts = path.components();
        match parts.next() {
            Some(Component::Normal(first)) if first == top.get_or_insert_with(|| first.to_os_string()).as_os_str() => {}
            _ => return Err(refuse("bad_archive", "An archive entry is outside the package folder.")),
        }
        let mut relative = PathBuf::new();
        for part in parts {
            match part {
                Component::Normal(name) => relative.push(name),
                _ => return Err(refuse("bad_archive", "An archive entry has an unsafe path.")),
            }
        }
        let destination = target.join(&relative);
        if kind.is_dir() {
            make_dir(&destination, 0o755).map_err(io)?;
        } else if kind.is_file() {
            if relative.as_os_str().is_empty() {
                return Err(refuse("bad_archive", "An archive entry has an unsafe path."));
            }
            let size = entry.header().size().map_err(io)?;
            if size > MAX_FILE || total.saturating_add(size) > budget {
                return Err(refuse("too_large", "The unpacked package is larger than the limit."));
            }
            if let Some(parent) = destination.parent() {
                make_dir(parent, 0o755).map_err(io)?;
            }
            let mode = entry.header().mode().unwrap_or(0o644);
            let mode = if mode & 0o111 != 0 { 0o755 } else { 0o644 };
            // Some registry archives list a file twice (`package/dist/a.js` and
            // `package/./dist/a.js`): the last entry wins, as with npm.
            match std::fs::remove_file(&destination) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(io(e)),
                _ => {}
            }
            let mut out = std::fs::OpenOptions::new().write(true).create_new(true).mode(mode).open(&destination).map_err(io)?;
            let copied = std::io::copy(&mut (&mut entry).take(size), &mut out).map_err(io)?;
            total += copied;
        } else {
            return Err(refuse("bad_archive", "An archive holds a link or a special file, which is never unpacked."));
        }
    }
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::GzEncoder;

    fn tarball(entries: &[(&str, &[u8], u32)]) -> Vec<u8> {
        let mut builder = tar::Builder::new(GzEncoder::new(Vec::new(), flate2::Compression::fast()));
        for (path, data, mode) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(*mode);
            header.set_cksum();
            // `append_data` refuses unsafe paths, so write the name bytes directly.
            let name = path.as_bytes();
            header.as_old_mut().name[..name.len()].copy_from_slice(name);
            header.set_cksum();
            builder.append(&header, *data).unwrap();
        }
        builder.into_inner().unwrap().finish().unwrap()
    }

    #[test]
    fn unpacking_keeps_files_and_exec_bits_and_refuses_escapes() {
        let dir = tempfile::tempdir().unwrap();
        let good = dir.path().join("good.tgz");
        std::fs::write(&good, tarball(&[("package/bin/run", b"#!/bin/sh\n", 0o755), ("package/lib/a.js", b"x", 0o600)])).unwrap();
        let target = dir.path().join("out");
        assert_eq!(unpack(&good, &target, 1 << 20).unwrap(), 11);
        assert_eq!(std::fs::metadata(target.join("bin/run")).unwrap().permissions().mode() & 0o777, 0o755);
        assert_eq!(std::fs::metadata(target.join("lib/a.js")).unwrap().permissions().mode() & 0o777, 0o644);

        for (n, bad) in [("package/../evil", "up"), ("/etc/passwd", "absolute")] {
            let path = dir.path().join(format!("{bad}.tgz"));
            std::fs::write(&path, tarball(&[(n, b"x", 0o644)])).unwrap();
            let err = unpack(&path, &dir.path().join(format!("o-{bad}")), 1 << 20).unwrap_err();
            assert_eq!(err.code, "bad_archive", "{n}");
        }
        assert!(!dir.path().join("evil").exists());

        // `@types/node` ships under `node/`; two top folders are refused.
        let typed = dir.path().join("typed.tgz");
        std::fs::write(&typed, tarball(&[("node/index.d.ts", b"x", 0o644)])).unwrap();
        unpack(&typed, &dir.path().join("typed"), 1 << 20).unwrap();
        assert!(dir.path().join("typed/index.d.ts").exists());
        let mixed = dir.path().join("mixed.tgz");
        std::fs::write(&mixed, tarball(&[("package/a", b"x", 0o644), ("other/b", b"x", 0o644)])).unwrap();
        assert_eq!(unpack(&mixed, &dir.path().join("mixed"), 1 << 20).unwrap_err().code, "bad_archive");
    }

    #[test]
    fn a_file_listed_twice_keeps_the_last_entry() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("p.tgz");
        std::fs::write(&archive, tarball(&[("package/dist/a.js", b"old", 0o644), ("package/./dist/a.js", b"new", 0o644)])).unwrap();
        let out = dir.path().join("out");
        unpack(&archive, &out, 1024).unwrap();
        assert_eq!(std::fs::read(out.join("dist/a.js")).unwrap(), b"new");
    }

    #[test]
    fn links_and_budget_overruns_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let mut builder = tar::Builder::new(GzEncoder::new(Vec::new(), flate2::Compression::fast()));
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Symlink);
        header.set_size(0);
        header.set_link_name("/etc/passwd").unwrap();
        header.set_path("package/link").unwrap();
        header.set_cksum();
        builder.append(&header, std::io::empty()).unwrap();
        let bytes = builder.into_inner().unwrap().finish().unwrap();
        let path = dir.path().join("link.tgz");
        std::fs::write(&path, bytes).unwrap();
        assert_eq!(unpack(&path, &dir.path().join("a"), 1 << 20).unwrap_err().code, "bad_archive");

        let big = dir.path().join("big.tgz");
        std::fs::write(&big, tarball(&[("package/x", &[0u8; 100], 0o644)])).unwrap();
        assert_eq!(unpack(&big, &dir.path().join("b"), 10).unwrap_err().code, "too_large");
    }

    #[test]
    fn a_download_must_come_from_the_registry_over_https() {
        let source = Source::default();
        assert!(source.url_for("https://registry.npmjs.org/a/-/a-1.tgz").is_ok());
        for bad in ["http://registry.npmjs.org/a.tgz", "https://evil.test/a.tgz", "https://registry.npmjs.org.evil.test/a.tgz", "ftp://registry.npmjs.org/a"] {
            assert_eq!(source.url_for(bad).unwrap_err().code, "bad_source", "{bad}");
        }
    }
}
