// SPDX-License-Identifier: AGPL-3.0-only
//! The confined helper: the process that applies a policy to itself and then
//! replaces itself with the provider program.
//!
//! The crate forbids `unsafe`, so no code can run between `fork` and `exec` in
//! the server. Instead the launcher starts the server binary again with
//! [`HELPER_ARG`]; `main` hands over to [`helper_main`] before anything else
//! starts. The helper sets the resource limits, enters a Landlock domain,
//! installs a seccomp filter and calls `exec`. Everything it applies survives
//! `exec` and is inherited by every descendant, and none of it can be undone.
//!
//! Layers, in the order they are applied:
//! 1. resource limits (`setrlimit`);
//! 2. Landlock: file system allow-list, TCP ports, abstract sockets, signals;
//! 3. seccomp: sockets by family, and the calls that widen the attack surface.
//!
//! The helper exits with [`EXIT_REFUSED`] when it cannot apply a layer. It never
//! runs the program with a weaker policy than asked.

use super::policy::{NetworkPolicy, SandboxPolicy};
use std::ffi::OsString;
use std::process::ExitCode;

/// First argument that selects helper mode.
pub const HELPER_ARG: &str = "--bots-sandbox-exec";

/// Exit status of the helper when the policy could not be applied.
pub const EXIT_REFUSED: u8 = 71;

/// Entry point, called by `main` before anything else starts. Arguments after
/// [`HELPER_ARG`]: `probe`, or `run <policy-json> <program> [args...]`.
pub fn helper_main(args: Vec<OsString>) -> ExitCode {
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(reason) => {
            eprintln!("sandbox: {reason}");
            ExitCode::from(EXIT_REFUSED)
        }
    }
}

#[cfg(target_os = "linux")]
fn run(args: &[OsString]) -> Result<(), String> {
    use std::os::unix::process::CommandExt;
    let mode = args.first().and_then(|a| a.to_str()).unwrap_or("");
    match mode {
        "probe" => {
            let policy = SandboxPolicy::new("/");
            apply(&policy)
        }
        "run" => {
            let [_, json, program, rest @ ..] = args else {
                return Err("missing arguments".into());
            };
            let json = json.to_str().ok_or("policy is not text")?;
            let policy: SandboxPolicy =
                serde_json::from_str(json).map_err(|e| format!("unreadable policy: {e}"))?;
            policy.validate().map_err(|e| e.to_string())?;
            apply(&policy)?;
            let error = std::process::Command::new(program).args(rest).exec();
            Err(format!("cannot start the program: {}", error.kind()))
        }
        _ => Err("unknown mode".into()),
    }
}

#[cfg(not(target_os = "linux"))]
fn run(_args: &[OsString]) -> Result<(), String> {
    Err("process confinement needs Linux".into())
}

/// Apply every layer to the current process.
#[cfg(target_os = "linux")]
fn apply(policy: &SandboxPolicy) -> Result<(), String> {
    set_limits(policy)?;
    enter_landlock(policy)?;
    install_seccomp(policy)
}

#[cfg(target_os = "linux")]
fn set_limits(policy: &SandboxPolicy) -> Result<(), String> {
    use rustix::process::{setrlimit, Resource, Rlimit};
    let l = &policy.limits;
    let set = |resource: Resource, soft: u64, hard: u64| {
        setrlimit(
            resource,
            Rlimit {
                current: Some(soft),
                maximum: Some(hard),
            },
        )
        .map_err(|e| format!("cannot set a resource limit: {e}"))
    };
    // After the soft CPU limit the kernel sends SIGXCPU, then SIGKILL at the
    // hard limit one second later.
    set(
        Resource::Cpu,
        l.cpu_seconds,
        l.cpu_seconds.saturating_add(1),
    )?;
    set(Resource::As, l.memory_bytes, l.memory_bytes)?;
    // The kernel counts every task of the user id, so the limit is the current
    // count plus the number of tasks this tree may add.
    let nproc = tasks_of_this_user().saturating_add(l.max_processes);
    set(Resource::Nproc, nproc, nproc)?;
    set(Resource::Fsize, l.max_file_bytes, l.max_file_bytes)?;
    set(Resource::Nofile, l.max_open_files, l.max_open_files)?;
    set(Resource::Core, 0, 0)
}

/// Tasks (processes and threads) that belong to the user of this process.
#[cfg(target_os = "linux")]
fn tasks_of_this_user() -> u64 {
    use std::os::unix::fs::MetadataExt;
    let Ok(own) = std::fs::metadata("/proc/self") else {
        return 0;
    };
    let uid = own.uid();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return 0;
    };
    let mut total = 0u64;
    for entry in entries.flatten() {
        let name = entry.file_name();
        if !name.to_string_lossy().bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let path = entry.path();
        if std::fs::metadata(&path).is_ok_and(|m| m.uid() == uid) {
            total += std::fs::read_dir(path.join("task"))
                .map(|t| t.count() as u64)
                .unwrap_or(1);
        }
    }
    // A margin of two for tasks that start while the limit is being set.
    total + 2
}

#[cfg(target_os = "linux")]
fn enter_landlock(policy: &SandboxPolicy) -> Result<(), String> {
    use landlock::{
        path_beneath_rules, Access, AccessFs, AccessNet, CompatLevel, Compatible, NetPort, Ruleset,
        RulesetAttr, RulesetCreatedAttr, RulesetStatus, Scope, ABI,
    };
    let abi = ABI::V6;
    let text = |e: landlock::RulesetError| e.to_string();
    let mut ruleset = Ruleset::default()
        .handle_access(AccessFs::from_all(abi))
        .map_err(text)?
        .scope(Scope::from_all(abi))
        .map_err(text)?;
    // TCP is handled in every mode: with no rule, no connection and no bind.
    // On a kernel without network rules this is required only when the policy
    // allows TCP, because the seccomp filter already closes the other case.
    let needs_net_rules = matches!(policy.network, NetworkPolicy::Tcp { .. });
    ruleset = ruleset
        .set_compatibility(if needs_net_rules {
            CompatLevel::HardRequirement
        } else {
            CompatLevel::BestEffort
        })
        .handle_access(AccessNet::from_all(abi))
        .map_err(text)?
        .set_compatibility(CompatLevel::BestEffort);
    let mut created = ruleset.create().map_err(text)?;
    created = created
        .add_rules(path_beneath_rules(
            &policy.read_only,
            AccessFs::from_read(abi),
        ))
        .map_err(text)?
        .add_rules(path_beneath_rules(
            ["/dev/null", "/dev/zero"],
            AccessFs::ReadFile | AccessFs::WriteFile | AccessFs::IoctlDev,
        ))
        .map_err(text)?
        .add_rules(path_beneath_rules(
            ["/dev/urandom", "/dev/random"],
            AccessFs::ReadFile,
        ))
        .map_err(text)?
        .add_rules(path_beneath_rules(
            [&policy.workspace],
            if policy.guard.is_some() {
                // Guarded workspace (#266): the root can be read and executed
                // but nothing can be created or written directly in it, so no
                // native memory folder or note can appear next to the
                // writable areas. Rights of a directory cover everything
                // below it, which is why only whole sub-directories are
                // granted back.
                AccessFs::from_read(abi)
            } else {
                AccessFs::from_all(abi)
            },
        ))
        .map_err(text)?;
    if let Some(guard) = &policy.guard {
        let writable: Vec<_> = guard.writable.iter().map(|d| policy.workspace.join(d)).collect();
        created = created
            .add_rules(path_beneath_rules(&writable, AccessFs::from_all(abi)))
            .map_err(text)?;
    }
    if let NetworkPolicy::Tcp { ports, .. } = &policy.network {
        for port in ports {
            created = created
                .add_rule(NetPort::new(*port, AccessNet::ConnectTcp))
                .map_err(text)?;
        }
    }
    let status = created.restrict_self().map_err(text)?;
    if status.ruleset == RulesetStatus::NotEnforced {
        return Err("Landlock is not available on this kernel".into());
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn install_seccomp(policy: &SandboxPolicy) -> Result<(), String> {
    use seccompiler::{
        BpfProgram, SeccompAction, SeccompCmpArgLen, SeccompCmpOp, SeccompCondition, SeccompFilter,
        SeccompRule,
    };
    use std::collections::BTreeMap;

    fn err<E: ToString>(e: E) -> String {
        e.to_string()
    }
    let when = |arg: u8, op: SeccompCmpOp, value: u64| {
        SeccompCondition::new(arg, SeccompCmpArgLen::Dword, op, value).map_err(err)
    };
    let family_not = |families: &[i32]| -> Result<Vec<SeccompRule>, String> {
        let conditions = families
            .iter()
            .map(|f| when(0, SeccompCmpOp::Ne, *f as u64))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(vec![SeccompRule::new(conditions).map_err(err)?])
    };

    let mut rules: BTreeMap<i64, Vec<SeccompRule>> = BTreeMap::new();
    // Calls that are never needed by an agent and widen the kernel surface.
    for call in [
        libc::SYS_ptrace,
        libc::SYS_process_vm_readv,
        libc::SYS_process_vm_writev,
        libc::SYS_io_uring_setup,
        libc::SYS_io_uring_enter,
        libc::SYS_io_uring_register,
        libc::SYS_mount,
        libc::SYS_umount2,
        libc::SYS_pivot_root,
        libc::SYS_unshare,
        libc::SYS_setns,
        libc::SYS_bpf,
        libc::SYS_perf_event_open,
        libc::SYS_userfaultfd,
        libc::SYS_keyctl,
        libc::SYS_add_key,
        libc::SYS_request_key,
        libc::SYS_open_by_handle_at,
        libc::SYS_kexec_load,
        libc::SYS_init_module,
        libc::SYS_finit_module,
        libc::SYS_delete_module,
    ] {
        rules.insert(call, Vec::new());
    }
    // No new user namespace through clone. clone3 takes its flags in memory,
    // where a filter cannot see them: it is refused and libc falls back to clone.
    rules.insert(
        libc::SYS_clone,
        vec![SeccompRule::new(vec![when(
            0,
            SeccompCmpOp::MaskedEq(libc::CLONE_NEWUSER as u64),
            libc::CLONE_NEWUSER as u64,
        )?])
        .map_err(err)?],
    );
    // Local socket pairs are allowed (a runtime uses them to talk to its own
    // children); every other family is not.
    rules.insert(libc::SYS_socketpair, family_not(&[libc::AF_UNIX])?);
    match &policy.network {
        NetworkPolicy::None => {
            for call in [
                libc::SYS_socket,
                libc::SYS_connect,
                libc::SYS_bind,
                libc::SYS_listen,
            ] {
                rules.insert(call, Vec::new());
            }
        }
        NetworkPolicy::Tcp { allow_udp, .. } => {
            let mut socket = family_not(&[libc::AF_INET, libc::AF_INET6])?;
            if !allow_udp {
                socket.push(
                    SeccompRule::new(vec![when(
                        1,
                        SeccompCmpOp::MaskedEq(0xf),
                        libc::SOCK_DGRAM as u64,
                    )?])
                    .map_err(err)?,
                );
            }
            rules.insert(libc::SYS_socket, socket);
        }
    }
    let arch = std::env::consts::ARCH
        .try_into()
        .map_err(|_| "unsupported architecture".to_string())?;
    let filter = SeccompFilter::new(
        rules,
        SeccompAction::Allow,
        SeccompAction::Errno(libc::EPERM as u32),
        arch,
    )
    .map_err(err)?;
    let program: BpfProgram = filter
        .try_into()
        .map_err(|e: seccompiler::BackendError| e.to_string())?;
    seccompiler::apply_filter(&program).map_err(err)
}
