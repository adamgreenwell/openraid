# OpenRAID control API v1: protocol and job service

**Status:** Draft v1.0 — protocol types, version negotiation, capability discovery, error mapping, an in-process job service, framed JSON, a typed Rust client, a generated Python client stub, a Unix-domain-socket transport with peer-UID authentication and private socket-directory helpers, a Windows named-pipe transport with a current-user-only DACL, first-instance protection, and peer-token checks, and a Unix control daemon (`openraidd`) with a bounded concurrent accept loop, timeouts, and graceful shutdown are implemented. The Windows named-pipe daemon host and non-job methods (inventory, plan/apply, inspection) are still pending.

## Scope

This document defines the versioned local control protocol envelope and the job-facing portion of API v1. The protocol is transport-neutral JSON; the current implementation is an in-process service exposed only through local transports with peer authentication. It has no network listener.

The service is a single mutable object. Callers must serialize access to one service instance; concurrency and request queues belong to the daemon/transport layer.

## Envelope and versioning

Every request is:

```json
{
  "id": 7,
  "api": {"major": 1, "minor": 0},
  "method": {"type": "capabilities"}
}
```

Every response echoes `id` and the server's API version:

```json
{
  "id": 7,
  "api": {"major": 1, "minor": 0},
  "ok": true,
  "result": {"type": "capabilities", "capabilities": {"protocol": "openraid-control", "...": "..."}},
  "error": null
}
```

On failure, `ok` is false, `result` is null, and `error` is `{ "code": "<snake_case>", "message": "..." }`.

Compatibility rules:

- The server accepts a request only when `major == 1` and `minor <= 0`. A different major or a newer minor returns `unsupported_version` while preserving the request id.
- Within the same major, new optional fields or methods require a minor bump. Because requests use `deny_unknown_fields`, a server rejects a newer-minor request rather than silently ignoring fields it does not understand.
- Unknown method types and malformed JSON return `invalid_request`; malformed JSON has no usable id, so the response uses id 0.
- `control API` versioning is independent of ODF format version and application version.
- Response field order is not significant; clients must ignore fields they do not know only in a future-version negotiation path, not in v1 strict mode.

`serde`/`serde_json` are used for the current Rust implementation. The JSON field names and enum values are the wire contract; do not rename them without a version bump.

## Capability discovery

`capabilities` returns:

| Field | Meaning |
| --- | --- |
| `protocol` | Always `"openraid-control"` for this protocol |
| `api_major`, `api_minor` | Server protocol version |
| `job_kinds` | `scrub`, `rebuild`, `certify`, `zero`, `quick_zero` |
| `methods` | Supported method names in this server |
| `event_stream` | `true`: ordered job events are available via `list_events` |
| `plan_apply` | `false` in this implementation |
| `inspection` | `false` in this implementation |

Capabilities describe what this server instance actually implements. Features must not be advertised before their methods and authorization rules exist.

## Job methods

All timestamps are caller-supplied milliseconds; the protocol does not read a clock.

| Method (`type`) | Fields | Result |
| --- | --- | --- |
| `capabilities` | — | `Capabilities` |
| `create_job` | `array_uuid` (32 hex chars, non-zero), `kind`, `total_units`, `throttle` (nullable `{units_per_second, burst_units}`), `now_ms` | `Job` |
| `get_job` | `job` | `Job` |
| `list_jobs` | — | `Jobs` |
| `start_job` | `job`, `now_ms` | `Job` |
| `pause_job` | `job`, `now_ms` | `Job` |
| `resume_job` | `job`, `now_ms` | `Job` |
| `cancel_job` | `job`, `now_ms` | `Job` |
| `fail_job` | `job`, `reason`, `now_ms` | `Job` |
| `report_progress` | `job`, `completed_units`, `now_ms` | `Job` |
| `available_budget` | `job`, `now_ms` | `Budget` |
| `list_events` | `after_sequence`, `limit` (optional) | `Events` page with events whose sequence is greater; `limit` is clamped to 1..=256 (default 256) |

`array_uuid` is the 16-byte UUID encoded as 32 lowercase or uppercase hex characters; responses use lowercase hex. Job ids are unsigned integers starting at 1.

### Views

`Job` result:

```json
{
  "id": 1,
  "array_uuid": "0101...01",
  "kind": "rebuild",
  "state": {"state": "running"},
  "completed_units": 25,
  "total_units": 100,
  "throttle": {"units_per_second": 10, "burst_units": 30},
  "available_tokens": 5,
  "created_at_ms": 0,
  "last_update_ms": 5
}
```

`state` is an internally tagged value: `{"state":"queued"}`, `{"state":"running"}`, `{"state":"paused"}`, `{"state":"cancelled"}`, `{"state":"completed"}`, or `{"state":"failed","reason":"..."}`.

`Events` result:

```json
{
  "type": "events",
  "events": [],
  "next_after_sequence": 12,
  "has_more": false
}
```

`Event` entries carry `sequence`, `timestamp_ms`, `job_id`, `array_uuid`, `kind`, and an internally tagged `event`: `created`, `started`, `progress {completed_units, total_units}`, `paused`, `resumed`, `cancelled`, `completed`, `failed {reason}`, or `restored {paused}`.

`next_after_sequence` is the sequence of the last event in the page, or the request's `after_sequence` when the page is empty. `has_more` is true when additional events exist after the page. Clients page by passing `next_after_sequence` as the next `after_sequence` until `has_more` is false.

`Budget` contains `allowed_units` from the job manager's token bucket.

## Error codes

| Code | Meaning |
| --- | --- |
| `invalid_request` | Malformed JSON, unknown method type, unknown field, or invalid envelope |
| `unsupported_version` | Major differs or minor is newer than the server |
| `invalid_argument` | Invalid UUID, zero total, invalid throttle, bad progress value |
| `not_found` | Unknown job id |
| `conflict` | Another active job exists for the array, or conflicting checkpoint set |
| `invalid_state` | Operation is not allowed in the job's current state |
| `throttle_exceeded` | Progress exceeded the job's current token budget |
| `resource_exhausted` | A service quota was reached, such as the job limit |
| `unsupported` | Reserved for methods not supported by this server |
| `internal` | Checkpoint corruption/failure or exhausted id space |

Job errors from `openraid-jobs` map to these codes; messages are diagnostic text and not a stable interface. Clients should branch on `code`.

## Quotas and event retention

The in-memory service enforces bounded resource use:

- A `JobManager` retains at most **1024 jobs**. `create_job` beyond the quota returns `resource_exhausted`. The manager has no job-deletion operation yet, so terminal jobs count toward the quota; a daemon that runs long enough to reach it must be restarted or gain a retention policy in a future revision.
- At most **4096 events** are retained in memory. When the window is full, the oldest event is discarded first. Sequence numbers continue to increase monotonically; a gap between the requested `after_sequence` + 1 and the first returned event means older events were trimmed and are no longer available.
- `list_events` returns at most **256 events** per request and `list_jobs` returns at most the job quota. Both stay well below the 1 MiB frame limit, so an event-heavy service cannot produce an unrepresentable response.

These quotas protect the in-process service; a daemon must still add connection limits, request timeouts, and bounded queues at the transport layer (see the pending work in the [security review](../docs/security-review.md) and issue #96).

## Persistence and restart

The service wraps `JobManager`. A daemon can restore the manager from `openraid-jobs`'s `FileCheckpointStore` before constructing the service with `ControlService::with_jobs`, after which restored jobs appear through the same `get_job`/`list_jobs` calls. Restored running jobs are paused and require `resume_job`. The protocol does not yet expose checkpoint save/restore operations directly; the daemon owns them.

## Security and transport requirements

- The in-process service performs no authentication and no authorization. It must not be bound directly to a public or untrusted channel.
- A future local transport must restrict socket/named-pipe access to the intended service/user, authenticate peers, enforce request-size and rate limits, and reject unknown/oversized frames before dispatch.
- No TCP/UDP listener is part of v1.
- Error messages must not include secrets or file contents. The protocol currently includes no serials, paths, or credentials.
- `fail_job.reason` is caller-supplied text and may be surfaced to clients; transports/UI should treat it as untrusted and avoid echoing secrets.

## Implemented transports and client

### Framing

Each message in either direction is a four-byte little-endian length followed by that many UTF-8 JSON bytes. Length zero, lengths above `MAX_FRAME_BYTES` (1 MiB), truncated frames, and non-UTF-8 payloads are protocol errors. The server closes the connection on a framing error; a client sees a transport error. The frame limit is independent of the JSON API's semantic limits.

### Unix-domain socket (Linux and macOS)

`UnixServer::bind(path)`:

- refuses to replace a regular file, directory, or symlink at `path`;
- replaces an existing socket file;
- creates a mode-0600 socket;
- defaults the allowed peer UID to the server's effective UID.

`UnixServer::bind_private(path)` creates (if needed) or validates the parent directory first: it must be a real directory owned by the current effective UID with no group or other permission bits (0700). `ensure_private_socket_directory(directory)` exposes the same check for a daemon that manages its own runtime directory. A symlink, a non-directory, a directory owned by another user, or a shared directory is refused. Peer-UID authentication protects every request, but clients still trust the socket location; a service should use a private directory so another local user cannot pre-create or replace the path. Do not place the control socket in `/tmp` or another shared directory.

`UnixClient::connect(path)` verifies that `path` is a socket owned by the current effective UID with no group or other permission bits before connecting. This protects the client from a socket placed at the path by another local user in a shared directory. A socket created by the same user is within the same trust domain; the client does not cryptographically authenticate the server beyond this filesystem ownership check.

`serve_one(service)` accepts one connection, checks the peer UID using `SO_PEERCRED` on Linux and `getpeereid` on macOS, and returns `PeerRejected` (closing the connection) when it does not match. An authenticated connection is served sequentially, one framed request/response at a time, until clean EOF. The server removes its socket path on drop if it is still a socket.

`accept_timeout(timeout)` waits up to the given time for one connection and returns `AcceptOutcome::Connection(stream)`, `AcceptOutcome::PeerRejected`, or `AcceptOutcome::Timeout`; `wait_readable(stream, timeout)` exposes the bounded readiness check used by the daemon. `openraidd` builds its accept loop, connection limit, identity, and deadlines on these primitives; see [`docs/openraidd.md`](../docs/openraidd.md).

`UnixClient::connect(path)` connects and exchanges framed JSON. `set_allowed_uid` exists for test or explicit deployment configuration; daemons should normally leave it at the current effective UID. Peer authentication is identity only; the transport does not encrypt traffic, and socket file permissions are part of the access boundary.

### In-process and typed client

`InProcessTransport` wraps a shared `Arc<Mutex<ControlService>>` for embedding and tests. `ControlClient<T: ClientTransport>` assigns fresh correlation ids, encodes typed `Method` values, verifies the response id matches, and returns the decoded `Response` (including server error responses). Transport/framing failures are `ClientError::Transport`; malformed or mismatched responses are `ClientError::Protocol`.

### Windows named pipe

`WindowsServer::new(name)` validates a pipe name with no path separators. `serve_one(service)` creates a byte-mode duplex named-pipe instance with `PIPE_REJECT_REMOTE_CLIENTS`, `FILE_FLAG_FIRST_PIPE_INSTANCE`, and an explicit protected DACL granting full access only to the current process user's SID (`ConvertSidToStringSidW`, `ConvertStringSecurityDescriptorToSecurityDescriptorW`, SDDL `D:P(A;;GA;;;<user-sid>)`), waits for one client, and authenticates the client by comparing the client process token's user SID with the server process token's user SID (`GetNamedPipeClientProcessId`, `OpenProcessToken`, `GetTokenInformation(TokenUser)`, `EqualSid`). A mismatched user returns `ServeOutcome::PeerRejected` with the pipe closed. `WindowsClient::connect(name)` opens the pipe and exchanges framed JSON like the Unix client. The first-instance flag makes a pre-created pipe at the same name fail loudly instead of being mistaken for the service.

The Windows transport is compile-checked on `x86_64-pc-windows-msvc` and exercised by a `windows-latest` CI job.

### Daemon lifecycle and accept-loop implementation

The transport primitives above do not include a daemon. On Unix, `openraidd` (the `daemon` module and binary in `crates/openraid-control`) implements the following contract:

- **Binding:** validates the parent with `ensure_private_socket_directory`, refusing shared, symlinked, foreign-owned, or non-directory parents and creating a missing parent with mode 0700. A live listener at the path is never replaced: the daemon probes the existing socket (confirming a transient `connect` on macOS with a second connection after 20 ms), refuses startup if it is live, and removes a confirmed stale socket only if its device/inode identity is unchanged. It then binds with `UnixServer::bind_new`, which refuses any existing path so a concurrent startup cannot unlink a live endpoint. Non-socket paths are refused. The socket path is removed on clean shutdown. Windows pipe first-instance protection remains in `WindowsServer::serve_one`; a Windows daemon host is pending.
- **Accept loop:** keeps accepting after `AcceptOutcome::PeerRejected`; a rejected peer does not stop the service or block later clients. Accept errors are logged and backed off up to one second rather than busy-looping.
- **Concurrency and bounds:** serves at most `max_connections` connections (default 16, 1–1024). A connection over the limit is accepted, counted, and closed immediately without affecting active connections. Each connection has a worker thread; one in-memory `ControlService` is shared behind a mutex that is held only while decoding/dispatching one request, never during I/O.
- **Timeouts and framing:** an idle deadline applies between requests and a separate overall deadline applies to each request frame read and response write. I/O waits are sliced so shutdown is observed promptly, and sub-millisecond write remainders are rounded up to 1 ms so socket timeouts stay valid. The 1 MiB frame limit is enforced before dispatch; a timeout, truncated frame, invalid length, or non-UTF-8 payload closes that connection. Per-connection resources are released on every exit path.
- **Shutdown:** stops accepting new connections, closes active connections within the configured grace period (default 5 s), lets in-flight requests finish or fail cleanly, and removes the Unix socket path. `SIGINT` and `SIGTERM` request shutdown; exit code is 0.
- **Logging and error text:** protocol/parse errors are logged only through `sanitize_log_text`, which replaces control characters with `?`, caps the message at 512 characters, and marks truncation with `...`. Request bodies, credentials, member serials, and `fail_job.reason` are never logged. `--quiet` suppresses lifecycle events.
- **Endpoint trust:** clients use the endpoint location documented by the service and verify Unix socket ownership/mode (as `UnixClient::connect` does). They do not scan for endpoints or treat network discovery as authentication.

### Generated client stub

The machine-readable schema is [`crates/openraid-control/schema/control-v1.json`](../crates/openraid-control/schema/control-v1.json). `tools/control/generate_client.py` renders `clients/python/openraid_control.py`, a standard-library-only Python client with:

- framing helpers (`encode_frame`, `read_frame`) and `UnixSocketTransport`;
- a `Client` class with one keyword-only wrapper per method and correlation-id handling;
- constants for protocol, API version, job kinds, and error codes.

Run `python3 tools/control/generate_client.py` after changing the schema; `--check` fails if the committed client is stale. CI runs the generator check and `clients/python/test_openraid_control.py`, which tests framing errors, method payloads, correlation ids, error responses, and id mismatch handling. The Python client is a Unix-socket client; a Windows named-pipe transport for Python is not generated yet (use the Rust client or extend the transport).

## Pending work

- Windows named-pipe daemon host and service integration (bounded accept loop, timeouts, shutdown); the transport primitives and first-instance/DACL policy exist, but `openraidd` currently exits with a not-implemented message on Windows (tracked under #68 and #82).
- Daemon persistence, request persistence/deduplication, and service supervision/installers; the current daemon keeps jobs and events in memory and runs in the foreground.
- Methods for inventory, inspection, plan/apply, confirmations, audit events, and capability-gated maintenance.
- Framing, maximum message size, timeouts, and connection lifecycle rules for streaming events.
- Persisted/deduplicated request ids and cancellation policy.

## Conformance evidence

`crates/openraid-control/tests/protocol.rs` covers typed request/response JSON round-trips, capability discovery, the full job lifecycle through JSON requests, event paging and cursor advance, job-quota exhaustion, event filtering, version rejection, malformed/unknown/extra-field requests, and stable mapping of job errors to control error codes. `tests/transport.rs` covers frame round-trips and rejection cases, the in-process typed client, response-id/JSON protocol errors, Unix socket permissions, private socket-directory creation and shared/symlinked-directory refusal, authenticated request/response serving, wrong-UID rejection, refusal to replace non-socket paths, and (on Windows) named-pipe serving, same-user token authentication, invalid pipe names, and current-user SID/DACL construction. `tests/daemon.rs` covers the daemon: concurrent clients sharing one service, connection-limit rejection and recovery, request and idle timeouts, invalid frames, shared-directory refusal, private parent creation and socket mode, refusal to steal a live socket, stale-socket replacement, the `openraidd` + `openraidctl` binaries, and `SIGTERM` shutdown. Unit tests in `src/daemon.rs` cover log sanitization and an accept loop that continues after `PeerRejected`. `clients/python/test_openraid_control.py` covers the generated Python client stub.

## Change log

| Version | Change |
| --- | --- |
| v1.0 | Initial control protocol envelope and job methods |
