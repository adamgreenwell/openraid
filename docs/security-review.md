# OpenRAID security review record

**Review ID:** SEC-REVIEW-001

**Date:** 2027-01-01 (UTC)

**Reviewed commit:** `b169b08` (initial software-only scope)

**Status:** initial review completed for the implemented software-only components. The platform-layer review is still pending because the privileged daemon, platform adapters, drivers, installers, update paths, and signing infrastructure do not exist yet. This record does not close issue #84 and does not certify a release.

## Scope

In scope:

- `openraid-core`: ODF encoding/decoding and copy selection, geometry mapping, parity and recovery, range plans, array state machine, read-only verification;
- `openraid-sim`, `openraid-plan`, `openraid-jobs`, `openraid-inspect`, `openraid-maintenance`, `openraid-ffi`, and `openraid-control`;
- the local control transports (Unix-domain sockets and Windows named pipes), the in-process job service, and the generated Python client stub;
- CI configuration, dependency policy, content hygiene, and the SBOM/checksum/release-metadata tooling.

Out of scope because the components do not exist yet:

- the privileged daemon/service and its accept loop, policy, and audit surfaces;
- the Linux ublk adapter, macOS driver and client app, and Windows Storport driver/service;
- installers, packages, platform signing, notarization, and update/notification paths;
- physical hardware lanes and lab infrastructure;
- maintainer repository settings such as branch protection, tag protection, and the protected release environment.

## Inputs and method

Inputs: [`threat-model.md`](threat-model.md), [`SECURITY.md`](../SECURITY.md), architecture and specifications, [`04-test-plan.md`](04-test-plan.md), [`ci-release-gates.md`](ci-release-gates.md), [`release-process.md`](release-process.md), ADRs, the CI workflows, and the current source.

Method:

1. Walked each trust boundary and threat-register entry in [`threat-model.md`](threat-model.md) and checked the code, tests, and CI evidence for the stated control.
2. Reviewed parsing and validation paths, plan/apply and destruction preconditions, the C ABI boundary, the inspector/redaction code, the control protocol and both local transports, job/checkpoint state, and release tooling.
3. Ran local gates: formatting, clippy, workspace tests, FFI tests, the C ABI smoke test (including the sanitizer build), content hygiene, dependency policy, generated-client checks, release-tool tests, SBOM generation, and checksum verification.
4. Checked CI evidence on the reviewed commit, including the Windows runner for the named-pipe path.
5. Recorded findings by severity, owner, and tracking issue; updated register statuses where implementation had moved ahead of the previous review.

## Controls reviewed

| Area | What was checked | Outcome |
| --- | --- | --- |
| ODF parsing and copy selection | Strict decode, reserved bytes, CRC32C, length and bounds checks, generation/conflict rules | No findings; fuzz targets, mutation tests, and Miri cover the parser |
| Mapping, parity, and recovery | Bounded geometry, over-limit errors, fail-closed recovery, independent oracle and vectors | No findings |
| Plan/apply and safeguards | Canonical state/plan digests, confirmation TTL and binding, replay/tamper/stale rejection, protection flag, destructive preconditions, RAID 1 member-removal restrictions | No findings |
| Jobs and checkpoints | Explicit state transitions, checksummed checkpoint decode, restore semantics, conflict handling, job/event quotas and event pagination | No open finding in the in-memory service; daemon connection limits remain with SR-04 |
| C ABI | Null, alignment, size, and length validation; caller-owned buffers; no unwinding across the boundary; `forbid(unsafe_code)` core | No findings; caller pointer-validity contract is documented |
| Inspector and support redaction | Read-only superblock access, fingerprint prefix only, path/credential/serial redaction | No findings; redaction is best-effort for free text and is not a trust boundary |
| Control protocol | Strict request schema, unknown-field rejection, version negotiation, frame-size cap, correlation ids | No protocol bypass found; resource limits tracked as SR-02 |
| Unix transport | Mode 0600 socket, peer-UID authentication, private-directory helper, refusal to replace non-socket paths, cleanup | SR-03 partially fixed at the transport layer |
| Windows transport | Duplex byte-mode pipe, remote-client rejection, protected user-only DACL, peer-user SID check | SR-01 fixed during this review |
| CI and supply chain | Locked dependencies, `cargo deny`, content hygiene, no secrets in pull-request jobs, SBOM and checksum artifacts | No new finding; signing, provenance, and protected-environment settings remain release gates |

## Findings

| ID | Severity | Finding | Disposition | Owner | Tracking |
| --- | --- | --- | --- | --- | --- |
| SR-01 | Low | The Windows named pipe was created with the default security descriptor, so other local users could open a connection and were rejected only after the peer-user token check. | **Fixed** in `b169b08`: the pipe now uses an explicit protected DACL granting full access only to the current process user SID (`D:P(A;;GA;;;<user-sid>)`), with the peer SID check retained as defense in depth and a Windows-only test for SID and descriptor construction. The permissive default did not bypass the peer check; this is defense in depth and removes avoidable cross-user connection attempts. | Maintainer | Fixed; validated by the `windows-latest` CI job |
| SR-02 | Low | `ControlService` keeps all jobs and events without a quota, and `list_events` returns every event after a sequence with no bound. An authenticated local client can grow memory without limit, and a large event history can exceed the 1 MiB response frame. | **Fixed in the in-memory service.** `JobManager` caps jobs at 1024 (beyond that `create_job` returns `resource_exhausted`) and retains at most 4096 events, dropping oldest first while sequence numbers stay monotonic. `list_events` returns pages of at most 256 events with `next_after_sequence` and `has_more`, and rejects `limit: 0`. Daemon connection/request limits and timeouts remain with SR-04. | Maintainer | #96 |
| SR-03 | Low | `UnixServer::bind` replaces an existing socket at the path and applies mode 0600 after `bind`. Peer-UID authentication rejects requests from other local users, so this is not an authorization bypass, but placing the socket in a group- or world-writable directory would let another local user pre-create or remove the path. Clients also do not authenticate the server before sending requests. | **Transport primitives fixed.** `UnixServer::bind_private` / `ensure_private_socket_directory` create or validate a real 0700 directory owned by the service user and refuse shared, symlinked, or foreign-owned directories. `UnixClient::connect` verifies the endpoint is a socket owned by the current effective user with no group/other permissions before connecting. The Windows pipe now sets `FILE_FLAG_FIRST_PIPE_INSTANCE`. Remaining: the daemon must call these helpers and centralize its runtime-directory/naming policy; client endpoint trust is documented in the control API spec. | Maintainer | #97 |
| SR-04 | Low | The transport primitives serve one connection at a time and return `ServeOutcome::PeerRejected`. A daemon accept loop that treats rejection as fatal, or that accepts connections without limits or timeouts, could be disrupted by local connection churn. | **Open** for the daemon integration. The accept loop must continue after rejection and apply connection limits and timeouts. | Maintainer | #96 |

No Critical or High findings were identified in the reviewed software-only scope. Findings are defense-in-depth, robustness, or daemon-integration hardening; none is a demonstrated bypass of authentication, plan validation, or storage-safety rules.

### Observations without a finding

- Malformed control requests return a parser message (including field or variant names) to the authenticated caller. No logging surface exists yet. If the daemon later logs these messages, error text should be bounded and sanitized first; this is part of #96.
- Support-report redaction is best-effort across free text. It reduces accidental disclosure in copied diagnostics but does not replace reviewing a report before sharing it.
- The Windows peer check resolves the client PID to a process token. A same-user process is already permitted, and a different user gaining access through PID reuse is not plausible without controlling a process in the server user's session; the explicit DACL makes that path unnecessary anyway.

## Threat-register disposition

[`threat-model.md`](threat-model.md) was updated alongside this review:

- TM-07, TM-08, and TM-09 now reflect the implemented plan/apply safeguards, transport authentication, and control-protocol validation.
- TM-10, TM-11, TM-12, and TM-15 now distinguish implemented software-only controls from pending platform, logging, and signing work.
- TM-19 was added for local endpoint spoofing/hijack and is tracked with SR-03 in #97.

## Initial review checklist

- [x] Every implemented trust boundary has a named owner and a validation strategy; platform owners are named in the threat model and are revisited when those components land.
- [x] Every implemented parser has a fuzz target and malformed-input regression tests (ODF decode/reseal, control inputs, control protocol).
- [x] Every destructive operation in the plan/apply layer has identity preconditions, protection checks, and a fail-closed path.
- [ ] Every crash/fault interleaving required by the write-intent design has a simulator test or is explicitly open; journal implementation is still pending.
- [x] Implemented privilege boundaries use least privilege and peer identity checks; daemon lifecycle hardening is tracked in #96 and #97.
- [x] CI and release tooling keep secrets out of pull-request jobs and repository content; no signing credential is configured.
- [ ] Release artifacts are built from locked sources, signed in a protected environment, and verified before publication; tooling exists, but signing keys, protected settings, and packages do not.
- [x] Open findings have a severity, an owner, and a tracking issue (#96, #97).

## SEC-REVIEW-002: macOS DriverKit adapter design review (2027-01-01)

**Scope:** design review only. The real macOS adapter does not exist yet; inputs were [ADR 0004](decisions/0004-macos-driverkit-data-plane.md) (Proposed), [`specs/macos-driverkit-adapter.md`](../specs/macos-driverkit-adapter.md), the [macOS runbook](macos-runbook.md), and the Phase 0 RAM-backed DriverKit spike under [`spikes/macos-software-scsi/`](../spikes/macos-software-scsi/README.md). This review does not replace the implementation-level review required before any macOS adapter ships.

### What was reviewed

- DriverKit software-controller mode (`kIOPropertySoftwareIOKey` via `UserSetHBAProperties`, `UserCopyDataBuffer` payload access) and the absence of DMA mappings;
- the host app / DriverKit dext / storage helper / portable core split and least-privilege expectations;
- SCSI CDB validation, 4096-byte core-block to SCSI logical-block translation, and error/sense behavior;
- request and buffer ownership, dispatch-queue/callback contexts, cancellation, timeouts, helper disconnect, and shutdown paths;
- activation, user approval, Developer ID signing, notarization, and the entitlement scope;
- the user-client boundary between the dext and the helper.

### Findings

| ID | Severity | Finding | Disposition | Owner | Tracking |
| --- | --- | --- | --- | --- | --- |
| DR-01 | Low (release gate) | The user-client entitlement must name the bundle ID of the process that connects to the dext. The current distribution request names the host app (`com.adamgreenwell.openraid`), but the design places member-disk I/O in a storage helper. If the helper is a separate signed bundle, it cannot connect without being added to `com.apple.developer.driverkit.userclient-access`; otherwise the host app must own the user-client connection. | **Open** — resolve the helper/client bundle identity before distribution provisioning; update the entitlement request if needed. | Maintainer | #14, #47 |
| DR-02 | Low | The user-client data path (copy-based vs shared memory), queue-depth caps, and helper authentication are not yet implemented or measured. An unbounded or unauthenticated transport could let a buggy or hostile client exhaust dext memory or stall SCSI completions. The design requires bounded in-flight records/queues and entitlement-scoped access. | **Open** — prototype the user-client data path and enforce fixed limits in the first adapter milestone. | Maintainer | #40 |
| DR-03 | Low | Buffer ownership spans the dext and the helper. A response arriving after cancellation, timeout, helper disconnect, or deactivation must not release the `IOBufferMemoryDescriptor` twice or complete the same task twice. The design requires a completion-once rule, release after the completion callback, and discard of late replies. | **Open** — implement and stress-test cancellation/timeout/disconnect/deactivation paths. | Maintainer | #40 |
| DR-04 | Low | The SCSI CDB parser is a new untrusted-input surface. It must validate CDB length/opcode, LUN, LBA range, transfer length, direction, and buffer size before any member I/O, and fail closed. The spike has a small hand-written parser but no fuzz target or property tests yet. | **Open** — add parser tests and a fuzz target before the adapter handles real arrays. | Maintainer | #40 |

No Critical or High findings were identified in the design. DR-01 is a distribution/entitlement gate rather than a code vulnerability; DR-02 through DR-04 become code findings if the implementation omits the stated controls. The design appropriately keeps RAID mapping and member-device access out of the dext and requires SCSI validation on both sides of the user-client boundary.

## Next review gates

- Entry to the platform-adapter phase: review the daemon/service, socket/named-pipe lifecycle, audit log, and privilege separation before any write-capable platform adapter is built.
- Before public beta and 1.0: review drivers and installers, update/notification paths, signing infrastructure, lab evidence, and closure of all Critical/High findings.

The triggers and cadence in [`threat-model.md`](threat-model.md) apply.
