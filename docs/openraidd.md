# `openraidd` local control daemon

**Status:** Unix control daemon implemented for the control API v1 job and event methods. It binds a private Unix-domain socket, serves the in-memory job service, and is exercised end to end by `openraidctl`. It is **not** a storage service: there is no platform adapter or driver behind it, no persistence, no service installer, and no Windows named-pipe daemon host yet. Jobs and events are lost on restart.

## Build and run

```bash
cargo build --release -p openraid-control --bin openraidd
cargo build --release -p openraid-control --bin openraidctl
```

Start the daemon with a socket in a private runtime directory. The parent directory is created with mode 0700 if it does not exist, and must be a real directory owned by the current user with no group or other permissions.

```bash
mkdir -p "${XDG_RUNTIME_DIR:-$HOME/.openraid-run}"
openraidd --socket "${XDG_RUNTIME_DIR:-$HOME/.openraid-run}/openraid/control.sock"
```

The socket's parent directory is `.../openraid`; `bind_private` creates it with mode 0700 if needed. The socket itself is mode 0600. A path directly inside a shared directory (for example `/tmp/control.sock`) is refused because the parent directory check fails. Prefer a service-owned runtime directory such as `/run/openraid/` when packaging installs the daemon.

In another terminal:

```bash
openraidctl --socket "${XDG_RUNTIME_DIR:-$HOME/.openraid-run}/openraid/control.sock" capabilities
openraidctl --socket "${XDG_RUNTIME_DIR:-$HOME/.openraid-run}/openraid/control.sock" job create \
  --array-uuid 01010101010101010101010101010101 --kind scrub --total-units 10
openraidctl --socket "${XDG_RUNTIME_DIR:-$HOME/.openraid-run}/openraid/control.sock" job list
openraidctl --json --socket "${XDG_RUNTIME_DIR:-$HOME/.openraid-run}/openraid/control.sock" events --after-sequence 0
```

Stop the daemon with `Ctrl+C` (`SIGINT`) or `SIGTERM`. It stops accepting, closes active connections within the shutdown grace period, removes the socket path, and exits 0.

## Options

| Option | Default | Meaning |
| --- | --- | --- |
| `--socket <path>` | `OPENRAID_CONTROL_SOCKET` | Unix-domain socket path; one of the two is required |
| `--max-connections <n>` | 16 | Concurrent connections served; 1–1024. Additional connections are accepted and closed immediately |
| `--idle-timeout-ms <ms>` | 30000 | Close a connection that waits this long between requests |
| `--request-timeout-ms <ms>` | 10000 | Deadline for reading one request frame and for writing its response |
| `--shutdown-grace-ms <ms>` | 5000 | How long shutdown waits for active connections before detaching workers (may be 0) |
| `--quiet` | off | Suppress connection lifecycle events on standard error |
| `-h`, `--help` | | Show usage |
| `--version` | | Show the version |

Exit codes: `0` clean shutdown, `1` runtime or bind error, `2` usage error.

The idle and request timeouts must be greater than zero, shutdown grace may be zero, and all three are capped at 86,400,000 ms (24 hours). `--max-connections` and all timeouts are validated before binding.

## Endpoint and directory policy

- **Private runtime directory:** binding uses `UnixServer::bind_private`. The parent directory must be owned by the current effective user and have no group or other permission bits. A symlink, non-directory, foreign-owned directory, or shared directory is refused. A missing parent directory is created with mode 0700.
- **Mode 0600 socket:** the socket is restricted to the current user.
- **Single live instance:** before binding, the daemon probes an existing path. A socket with a live listener is not replaced; startup fails with `AlreadyExists` and the running daemon keeps serving. On macOS a single `connect` to a freshly stale socket can transiently succeed, so liveness is confirmed with a second connection after 20 ms. A confirmed stale socket file is removed only if its device/inode identity has not changed, and the new socket is created with `UnixServer::bind_new`, which refuses any existing path; a concurrent startup therefore cannot unlink a live instance's socket. A regular file, directory, or symlink at the path is refused.
- **Cleanup:** a clean shutdown removes the socket path. If the process is killed without shutdown (for example `SIGKILL`), the stale socket is replaced on the next start.
- **Clients:** `openraidctl` verifies that the socket is owned by the current effective user with no group or other permission bits before connecting. Do not point clients at shared directories, and do not proxy the socket or named pipe over the network.

The Windows named-pipe transport uses a protected current-user-only DACL, `PIPE_REJECT_REMOTE_CLIENTS`, a first-instance flag, and a peer-user SID check. The Windows service host that would create the pipe with `openraidd` is not implemented yet; see issues #68 and #82.

## Accept loop, limits, and timeouts

- The accept loop keeps running after a peer with a different UID is rejected (`AcceptOutcome::PeerRejected`), after malformed or oversized frames, and after connection timeouts.
- At most `--max-connections` connections are served at once. A connection over the limit is accepted, counted, and closed immediately; the active connections are unaffected. A slot is released when its worker exits.
- Each connection has an idle deadline for the next request and a separate overall deadline for reading one request frame and writing its response. Near-zero remaining time is rounded up to 1 ms so the socket timeout always has a valid time value.
- Frames are limited to 1 MiB before dispatch. A malformed, truncated, zero-length, oversized, or non-UTF-8 frame closes that connection without a response.
- Accept errors are logged, back off up to one second, and do not terminate the daemon. Temporary errors cannot cause a busy loop.
- One in-memory `ControlService` is shared by all workers behind a mutex. The lock is held only while decoding/dispatching one request; it is never held during network I/O.
- Idle waits and I/O loops are sliced so a shutdown request is observed promptly. Active connections are closed within the shutdown grace period; any worker still running at the deadline is detached and the process exits.
- The service keeps at most 1024 jobs and 4096 events; event pages are at most 256 entries. See [`specs/control-api.md`](../specs/control-api.md).

## Logging and sanitization

Lifecycle events go to standard error prefixed with `openraidd:` unless `--quiet` is set: startup, rejections, limit hits, timeouts, protocol errors, and shutdown counters. Control-protocol error text is untrusted input. Before logging, `sanitize_log_text` replaces every control character with `?`, caps the message at 512 characters, and marks truncation with `...`, so a malformed request cannot inject newlines or terminal escapes. Request bodies, job payloads, credentials, and member identifiers are never logged. The `fail_job.reason` and API error strings are not logged by the daemon.

## Current scope and limitations

- Only the job and event methods advertised by `capabilities` are served; `plan_apply` and `inspection` are `false`.
- Jobs and events are in memory. A daemon restart loses them; there is no checkpoint store or request deduplication in the daemon yet.
- The daemon runs in the foreground and has no systemd/launchd unit, privilege separation, or installer. Service integration is tracked under #30, #35, #80, and #82.
- The Windows named-pipe daemon accept loop is not implemented; `openraidd` exits with a message on Windows. Windows service integration is tracked under #68 and #82.
- The daemon is not a storage data path. It cannot create, import, expose, or mount arrays.

## Tests

`crates/openraid-control/tests/daemon.rs` covers concurrent clients sharing one service, connection-limit rejection and recovery, request read timeouts, idle timeouts, invalid-frame handling, refusal of shared directories, private parent-directory creation and socket mode, refusal to replace a live socket, stale-socket replacement, the compiled `openraidd` + `openraidctl` pair, and `SIGTERM` shutdown. `tests/transport.rs` adds a `bind_new` refusal test and (on Windows) a first-instance collision test. Unit tests in `crates/openraid-control/src/daemon.rs` cover log sanitization and an accept loop that continues after `PeerRejected` and stops cleanly. The same tests run on the Ubuntu CI job; macOS runs them locally when a host is available.
