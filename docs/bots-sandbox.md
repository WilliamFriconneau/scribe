# Bots: confinement of provider processes

Status: part of the `bots` feature (#254). Code:
`crates/server/src/bots/sandbox/`. Tests: `crates/server/tests/bots_sandbox.rs`.

Every provider that runs a process of its own runs it inside a sandbox. The
demo provider runs no process and needs none. No other provider starts when
the sandbox is unavailable, unless an administrator sets an explicit override
that is journaled (see "Override").

## Threat model

A provider process is an agent CLI or a plugin written by someone else. It
receives text from users and from notes, so it can be steered by prompt
injection, and it may simply be buggy. The sandbox assumes the process is
hostile to the host and tries to limit what it can reach if it is.

Protected assets:

- the data directory of Scribe (database, keys, journals);
- the workspaces of other nodes;
- environment variables of the server (which may hold secrets);
- the loopback and local network services of the host;
- the machine's CPU, memory, process table and disk against runaway use.

Out of scope: a kernel vulnerability, a hostile local user with the same
account, and anything the provider is allowed to send to its own API.

## Mechanism

The crate forbids `unsafe`, so nothing can run between `fork` and `exec` in the
server. The launcher starts the server binary again in helper mode
(`--bots-sandbox-exec`, handled at the top of `main`). The helper applies the
policy to itself and then replaces itself with the provider program. All layers
are inherited by every descendant and cannot be removed.

1. Resource limits (`setrlimit`): CPU time, address space, process count, file
   size, open files, no core files.
2. Landlock: the file system is an allow-list. Granted: the workspace
   (read, write, execute), read-only system paths (`/usr`, `/lib*`, `/bin`,
   certificates, resolver files), the plugin directory (read-only), and a few
   device files. Everything else, including the data directory, other
   workspaces and the home directory, is denied. TCP connect and bind are
   handled: with no rule they are denied. Abstract Unix sockets and signals
   are scoped to the domain on kernels that support it.
3. seccomp: no socket unless the network policy allows it; sockets of a family
   other than IPv4/IPv6 are refused even then; no `ptrace`, `io_uring`, `bpf`,
   `mount`, `unshare`, `setns`, key management, `perf_event_open`, module
   loading, or new user namespaces through `clone`.
4. Environment: cleared, then only names in the policy allow-list that the
   server has, plus fixed variables (`HOME` and `TMPDIR` point at the
   workspace). A manifest can ask for fewer variables, never more.
5. Wall clock: the launcher kills the process group at the deadline if the
   process is still the same one (pid and start time are compared; an unknown
   state is never treated as gone).

Policy checks before launch: all paths are absolute, grants are resolved
through symbolic links, and no grant may contain or enter a path of the
forbidden list (data directory, other workspaces).

## Policies are inherited and only tightened

`policy::merge(parent, request)` returns a policy that is never wider than the
parent's: the workspace must lie inside the parent's, read-only paths must lie
inside the parent's grants, environment names are intersected, the network can
only shrink (fewer ports, no datagrams, or none), every limit is the smaller of
the two, and forbidden paths are the union. What was cut is reported in
`Merged::clamped`. Tests cover each field and a sweep of combinations.

## Running a headless browser

Desktop Chromium cannot start in the sandbox: user namespaces stay refused and
its process singleton needs a local Unix socket, which the seccomp filter also
refuses. A headless shell works without changing either restriction.

The server provides a wrapper at `/usr/local/lib/scribe-tools/bin/chromium`,
also linked as `headless-browser`. It runs `chrome-headless-shell` with
`--no-sandbox --no-zygote --single-process --disable-gpu
--disable-dev-shm-usage`. Only the browser's own renderer sandbox is off; the
bot sandbox and the service restrictions stay unchanged.

A bot takes a screenshot with `chromium --screenshot=FILE URL`. Use HTTPS URLs
only: the policy allows TCP port 443 and nothing else. A bot cannot listen on a
local port, so a page served inside the sandbox is not reachable through
localhost. Every bot prompt repeats this instruction in its Environment section
(`docs/bots-organisation.md`).

The headless shell reserves more than 128 GiB of address space. `RLIMIT_AS`
caps address space, not resident memory, so the recommended policy sets
`memory_bytes` to 256 GiB (large margin; issue #370). No other limit or grant
changes.

## Override

`ARCULA_BOTS_ALLOW_UNCONFINED=1` lets an external provider start without a
sandbox when the probe says the sandbox is unavailable. The decision is written
to a journal (an append-only file or any `OverrideJournal`) before the provider
starts; if the write fails the provider is refused. A warning is also logged.
The override is not used and not recorded when the sandbox works.

## Availability

`sandbox::probe` runs the helper in probe mode, which applies every layer to
itself. That is the real test, not a version check. Landlock needs Linux 5.13
or later; TCP port rules need 6.7 or later (a policy that allows TCP fails
closed on an older kernel); signal and abstract socket scoping needs 6.12. The
`bwrap` tool and namespaces were evaluated and not used: they need an extra
installed program, cannot filter by TCP port, and user namespaces are disabled
on some systems. The repository already depends on `landlock`, `seccompiler`
and `libc`; `rustix` is added for safe `setrlimit` and `kill`.

## What the sandbox does not protect

- **Egress to the provider API.** Landlock filters TCP by port only, not by
  host or address. Allowing port 443 allows every host on port 443, so a
  confined process can still send data it can read (the workspace, its prompt,
  anything the server gave it) to any server on that port. Name resolution
  needs datagram sockets, which are not filtered by port. Restricting hosts
  needs a network namespace with a proxy; this is not done here.
- **Data given to the process.** Anything in the workspace, in the prompt, in
  tool results or in the environment allow-list is readable by the provider.
  Do not put secrets there; the token scope of #229 is the barrier for tools.
- **Side channels.** Timing, CPU load, disk usage and the existence of other
  processes of the same user are not hidden. `/proc` is not readable, but
  resource contention is observable.
- **Process count.** `RLIMIT_NPROC` counts every process of the user id, not
  only the tree. Use a dedicated user for the server, and a value above the
  number of processes that user normally has.
- **Memory.** `RLIMIT_AS` limits address space, not resident memory. Runtimes
  that reserve a large address range need a generous value. There is no
  cgroup, so there is no memory pressure accounting for the whole tree.
- **Wall clock and descendants.** The deadline kills the process group while
  the first process is alive. Descendants that leave the group, or outlive it,
  are bounded only by CPU and process limits.
- **Read access to system paths.** `/usr` and the other granted system paths
  are readable, including locally installed software.
- **Workspace per provider instance.** The workspace is part of the policy of a
  provider instance; one instance per node workspace gives per-node isolation.
- **Other platforms.** Linux only. Elsewhere the probe says unavailable and
  the gate refuses external providers.
- **Kernel features.** Behaviour on kernels without Landlock or with older ABI
  versions is designed to fail closed but has only been tested on a recent
  kernel.
