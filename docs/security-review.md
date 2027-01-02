# OpenRAID security review record

**Review ID:** SEC-REVIEW-001

**Date:** 2027-01-01 (UTC)

**Reviewed commit:** `b169b08` (initial software-only scope)

**Status:** initial review completed for the implemented software-only components, with same-day addenda covering the Unix control daemon (`openraidd`) and its accept loop, endpoint policy, and logging, the read-only macOS identity-mapping package (`macos/OpenRAIDIdentity`), and the Windows Storport test-signing spike (#15). The platform-layer review is still pending because the privileged storage service, production platform adapters, installers, update paths, and signing infrastructure do not exist yet. This record does not close issue #84 and does not certify a release.

## Scope

In scope:

- `openraid-core`: ODF encoding/decoding and copy selection, geometry mapping, parity and recovery, range plans, array state machine, read-only verification;
- `openraid-sim`, `openraid-plan`, `openraid-jobs`, `openraid-inspect`, `openraid-maintenance`, `openraid-ffi`, and `openraid-control`;
- the local control transports (Unix-domain sockets and Windows named pipes), the in-process job service, and the generated Python client stub;
- the Unix control daemon (`openraidd`): private socket-directory/liveness policy, bounded concurrent accept loop, per-connection deadlines, sanitized logging, and graceful shutdown (see the addendum);
- the read-only macOS identity-mapping Swift package (`macos/OpenRAIDIdentity`): IOKit/Disk Arbitration enumeration, normalization, fingerprint derivation, conflict detection, and BSD-object-to-member mapping (see the addendum);
- the test-signed Windows Storport Phase 0 spike (`drivers/windows/openraid-storport`): a root-enumerated virtual miniport exposing one read-only RAM disk, and its test-signing procedure (see the addendum);
- CI configuration, dependency policy, content hygiene, and the SBOM/checksum/release-metadata tooling.

Out of scope because the components do not exist yet:

- the privileged storage service and its policy/audit surfaces, and the Windows named-pipe daemon host (the Unix control daemon is covered by the addendum);
- the Linux ublk adapter, macOS driver and client app, and production Windows Storport driver/service (the Phase 0 Windows spike is covered by the addendum);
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
| Jobs and checkpoints | Explicit state transitions, checksummed checkpoint decode, restore semantics, conflict handling, job/event quotas and event pagination | No finding; quotas and pagination are enforced and the daemon bounds connections and request time (SR-02, SR-04 fixed) |
| C ABI | Null, alignment, size, and length validation; caller-owned buffers; no unwinding across the boundary; `forbid(unsafe_code)` core | No findings; caller pointer-validity contract is documented |
| Inspector and support redaction | Read-only superblock access, fingerprint prefix only, path/credential/serial redaction | No findings; redaction is best-effort for free text and is not a trust boundary |
| Control protocol | Strict request schema, unknown-field rejection, version negotiation, frame-size cap, correlation ids | No protocol bypass found; resource limits are enforced in the service and daemon (SR-02 fixed) |
| Unix transport | Mode 0600 socket, peer-UID authentication, private-directory helper, refusal to replace non-socket paths, cleanup | No finding; SR-03 fixed with the daemon's use of the private-directory, live-socket, and stale-socket policy |
| Unix control daemon | Bounded concurrent accept loop continues after peer rejection; per-connection idle and request read/write deadlines; one shared service mutex held only during dispatch; sanitized bounded log text; no request bodies or member identifiers logged; graceful shutdown removes the socket | No finding; SR-04 fixed (accept loop and timeouts) |
| macOS identity mapping | Read-only IOKit/Disk Arbitration enumeration (no device-node access or I/O); SHA-256 over durable identifiers, capacity, and interface only; transient BSD names, paths, and media/volume UUIDs excluded; missing hardware identifiers or duplicate values are not import-eligible; output sensitivity documented | No finding (see addendum) |
| Windows transport | Duplex byte-mode pipe, remote-client rejection, protected user-only DACL, peer-user SID check | SR-01 fixed during this review |
| CI and supply chain | Locked dependencies, `cargo deny`, content hygiene, no secrets in pull-request jobs, SBOM and checksum artifacts | No new finding; signing, provenance, and protected-environment settings remain release gates |

## Findings

| ID | Severity | Finding | Disposition | Owner | Tracking |
| --- | --- | --- | --- | --- | --- |
| SR-01 | Low | The Windows named pipe was created with the default security descriptor, so other local users could open a connection and were rejected only after the peer-user token check. | **Fixed** in `b169b08`: the pipe now uses an explicit protected DACL granting full access only to the current process user SID (`D:P(A;;GA;;;<user-sid>)`), with the peer SID check retained as defense in depth and a Windows-only test for SID and descriptor construction. The permissive default did not bypass the peer check; this is defense in depth and removes avoidable cross-user connection attempts. | Maintainer | Fixed; validated by the `windows-latest` CI job |
| SR-02 | Low | `ControlService` keeps all jobs and events without a quota, and `list_events` returns every event after a sequence with no bound. An authenticated local client can grow memory without limit, and a large event history can exceed the 1 MiB response frame. | **Fixed in the service and daemon.** `JobManager` caps jobs at 1024 (beyond that `create_job` returns `resource_exhausted`) and retains at most 4096 events, dropping oldest first while sequence numbers stay monotonic. `list_events` returns pages of at most 256 events with `next_after_sequence` and `has_more`, and rejects `limit: 0`. `openraidd` adds a connection cap (default 16, 1–1024), an idle deadline between requests, a per-request read/write deadline, and a 1 MiB frame limit before dispatch. | Maintainer | #96 fixed |
| SR-03 | Low | `UnixServer::bind` replaces an existing socket at the path and applies mode 0600 after `bind`. Peer-UID authentication rejects requests from other local users, so this is not an authorization bypass, but placing the socket in a group- or world-writable directory would let another local user pre-create or remove the path. Clients also do not authenticate the server before sending requests. | **Fixed.** `UnixServer::bind_private` / `ensure_private_socket_directory` create or validate a real 0700 directory owned by the service user and refuse shared, symlinked, or foreign-owned directories. `openraidd` binds only through that path, probes an existing socket, refuses startup when a live listener is present (confirming a transient macOS connect with a second connection), replaces only a stale socket file, and removes the socket on clean shutdown. `UnixClient::connect` verifies the endpoint is a socket owned by the current effective user with no group/other permissions before connecting. The Windows pipe uses `FILE_FLAG_FIRST_PIPE_INSTANCE`; the Windows daemon host is still pending. Client endpoint trust is documented in the control API spec and `docs/openraidd.md`. | Maintainer | #97 fixed |
| SR-04 | Low | The transport primitives serve one connection at a time and return `ServeOutcome::PeerRejected`. A daemon accept loop that treats rejection as fatal, or that accepts connections without limits or timeouts, could be disrupted by local connection churn. | **Fixed for the Unix control daemon.** `openraidd` continues accepting after `AcceptOutcome::PeerRejected`, malformed frames, and timeouts; backs off accept errors up to one second; serves at most `max_connections` concurrent workers with one shared service mutex held only during dispatch; applies sliced idle and per-request deadlines; sanitizes and bounds log text; and stops within the shutdown grace period. Tests cover concurrent clients, limit rejection/recovery, request and idle timeouts, invalid frames, and `PeerRejected` continuation. | Maintainer | #96 fixed |

No Critical or High findings were identified in the reviewed software-only scope. Findings are defense-in-depth, robustness, or daemon-integration hardening; none is a demonstrated bypass of authentication, plan validation, or storage-safety rules.

### Observations without a finding

- Malformed control requests return a parser message (including field or variant names) to the authenticated caller. The daemon logs such text only through `sanitize_log_text` (control characters replaced, 512-character cap, truncation marker); request bodies, job payloads, credentials, and member identifiers are not logged.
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
- [x] Implemented privilege boundaries use least privilege and peer identity checks; Unix control daemon lifecycle hardening (accept loop, limits, timeouts, private socket directory, sanitized logging) is implemented and tested.
- [x] CI and release tooling keep secrets out of pull-request jobs and repository content; no signing credential is configured.
- [ ] Release artifacts are built from locked sources, signed in a protected environment, and verified before publication; tooling exists, but signing keys, protected settings, and packages do not.
- [x] Open findings have a severity, an owner, and a tracking issue; SR-01 through SR-04 are fixed in the reviewed software-only scope.

## SEC-REVIEW-001 addendum: Unix control daemon (2027-01-01)

**Scope:** `crates/openraid-control/src/daemon.rs`, `src/bin/openraidd.rs`, the new `UnixServer::accept_timeout` / `wait_readable` helpers in `src/unix.rs`, and `tests/daemon.rs`. This addendum closes the daemon-integration items left open by SR-02, SR-03, and SR-04.

Reviewed:

- **Endpoint policy:** binds only through the private-directory helper; refuses shared/symlinked/foreign-owned parents; probes existing endpoints; does not steal a live socket; replaces only a stale socket; removes the socket on clean shutdown; clients still verify ownership and mode.
- **Accept loop and concurrency:** continues after peer-UID rejection and accept errors; backs off rather than busy-looping; caps concurrent connections; closes over-limit connections without disturbing active ones; one shared `ControlService` mutex is held only during request dispatch.
- **Deadlines and framing:** one idle deadline between requests, one overall read deadline and one overall write deadline per request; sliced waits so shutdown is observed promptly; near-zero timeout slices are rounded up to 1 ms (observed macOS `EINVAL` otherwise); the 1 MiB frame limit is enforced before dispatch.
- **Logging:** lifecycle and protocol-error text goes through `sanitize_log_text`; no request bodies, job payloads, credentials, or member identifiers are logged; `--quiet` disables lifecycle events.
- **Shutdown:** `SIGINT`/`SIGTERM` stop acceptance, abort in-flight I/O promptly, wait for workers within the grace period, remove the socket, and exit 0.
- **Evidence:** 2 unit tests and 11 integration tests in `openraid-control`, including concurrency, limit rejection/recovery, idle and request timeouts, invalid frames, shared-directory refusal, live-socket refusal, stale-socket replacement, the compiled `openraidd` + `openraidctl` pair, and `SIGTERM` shutdown. The daemon suite was stress-run 40 times in parallel with no failures on macOS.

Outcome: SR-02, SR-03, and SR-04 are fixed in this scope. No new findings. Residual limitations are tracked outside the finding register: jobs/events are in memory and lost on restart; the Windows named-pipe daemon host and service integration are pending (#68/#82); the daemon is not a privileged storage service and does not expose arrays.

## SEC-REVIEW-001 addendum: macOS identity mapping (2027-01-01)

**Scope:** the read-only Swift package and `openraid-identity` CLI under `macos/OpenRAIDIdentity` (added for #42): IOKit `IOMedia` and backing storage-device characteristics, Disk Arbitration descriptions, normalization, fingerprint derivation, inventory mapping, conflict handling, and tests.

Reviewed:

- **Read-only surface:** enumerates IORegistry and Disk Arbitration descriptions; opens no device nodes, mounts no volumes, issues no I/O, listens on no socket, and sends no data. It runs with the invoking user's privileges.
- **Identity material:** the 32-byte fingerprint is SHA-256 over a versioned, length-prefixed encoding of durable serial/WWN identifiers, capacity, and interface protocol/interconnect/location. BSD names, bus/device/media paths, appearance time, media and volume UUIDs, model/revision, medium type, and block size are excluded; tests re-enumerate fixtures with different BSD names, bus paths, UUIDs, and appearance times and assert the fingerprint is unchanged.
- **Fail-closed mapping:** devices without a serial or WWN-class identifier, or with zero capacity, have no fingerprint and are not import-eligible; duplicate fingerprints, serials, or WWNs mark every involved member as a conflict and are not import-eligible; synthesized whole media (such as APFS containers) map to the backing physical whole disk rather than being treated as members.
- **Input handling:** text fields are trimmed, stripped of control characters, and bounded; WWN-class values must normalize to 8-64 hex digits; identifiers are placed in fixed-length fields in the fingerprint material.
- **Output sensitivity:** JSON and human output include device serials by design for identity verification. The README marks the output as sensitive and the tool sends nothing over the network. It is not a logging or telemetry path.
- **Evidence:** 21 Swift tests (18 fixture/unit tests and 3 live collector tests) pass on the current Mac and the dedicated M1; a live M1 run maps 20 BSD objects (including synthesized APFS media and volumes/snapshots) to the single physical `disk0` with a stable fingerprint across runs. The new `macOS identity mapping` CI job runs the package tests on a GitHub-hosted `macos-latest` runner.

Outcome: no findings. Limitations are recorded outside the register: only the internal Apple Fabric disk has been validated live; external USB/Thunderbolt/SATA/SAS hardware and integration into the helper/daemon/DriverKit adapter remain pending (#43/#44).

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
| DR-01 | Low (release gate) | The user-client entitlement must name the bundle ID of the process that connects to the dext. The current distribution request names the host app (`com.adamgreenwell.openraid`), but the design places member-disk I/O in a storage helper. If the helper is a separate signed bundle, it cannot connect without being added to `com.apple.developer.driverkit.userclient-access`; otherwise the host app must own the user-client connection. | **Design resolved** — the separate helper bundle `com.adamgreenwell.openraid.StorageHelper` owns the user client and carries `com.apple.developer.driverkit.userclient-access` naming `com.adamgreenwell.openraid.VirtualDisk`; the host app stays activation-only. Remaining action: include the helper bundle in Apple's entitlement/provisioning request. | Maintainer | #43, #47, #81 |
| DR-02 | Low | The user-client data path (copy-based vs shared memory), queue-depth caps, and helper authentication are not yet implemented or measured. An unbounded or unauthenticated transport could let a buggy or hostile client exhaust dext memory or stall SCSI completions. The design requires bounded in-flight records/queues and entitlement-scoped access. | **Partially addressed in the Phase 0 user client** — entitlement gate and unsigned-helper denial validated on the M1; one pending async read per client, 88-byte payload bound, and LBA/block/delay validation are enforced; exactly-once completion verified. Production queue depth, shared-memory vs copy transport, and helper authentication remain open. | Maintainer | #43, #48 |
| DR-03 | Low | Buffer ownership spans the dext and the helper. A response arriving after cancellation, timeout, helper disconnect, or deactivation must not release the `IOBufferMemoryDescriptor` twice or complete the same task twice. The design requires a completion-once rule, release after the completion callback, and discard of late replies. | **Partially addressed in the Phase 0 user client** — cancellation, helper-side timeout then cancel, busy rejection, and exactly-once delivery verified on the M1 at v0.1.13. Production buffer ownership across disconnect/deactivation and late-reply discard beyond a single request remain open. | Maintainer | #43, #48 |
| DR-04 | Low | The SCSI CDB parser is a new untrusted-input surface. It must validate CDB length/opcode, LUN, LBA range, transfer length, direction, and buffer size before any member I/O, and fail closed. The spike has a small hand-written parser but no fuzz target or property tests yet. | **Open** — add parser tests and a fuzz target before the adapter handles real arrays. | Maintainer | #43, #48 |

No Critical or High findings were identified in the design. DR-01 is a distribution/entitlement gate rather than a code vulnerability; DR-02 through DR-04 become code findings if the implementation omits the stated controls. The design appropriately keeps RAID mapping and member-device access out of the dext and requires SCSI validation on both sides of the user-client boundary. The design contracts for DR-02 through DR-04 are recorded in [`macos-driverkit-adapter.md`](../specs/macos-driverkit-adapter.md) (lock order, callback contexts, and race/leak/shutdown review); the implementation milestones #43 and #48 carry the open verification work.

## SEC-REVIEW-001 addendum: Windows Storport test-signing spike (2027-01-01)

**Scope:** the Phase 0 Windows driver spike under [`drivers/windows/openraid-storport`](../drivers/windows/openraid-storport/README.md) (added for #15): a root-enumerated x64 Storport virtual miniport with one 16 MiB read-only RAM disk, its INF/package, and the lab test-signing and verification procedure.

Reviewed:

- **Device boundary:** root-enumerated virtual miniport (`VirtualDevice = TRUE`) with one target and LUN; no hardware provider, no interrupts, no DMA, no access to physical devices or host disks, and no claim on the boot disk. The only storage is a 16 MiB nonpaged pool buffer filled once with a deterministic pattern.
- **SCSI surface:** bounds-checked LBA and transfer length, CDB length checks, READ(10/16), INQUIRY/VPD, READ CAPACITY, MODE SENSE, REPORT LUNS, and a fixed-size sense buffer; WRITE(10/16) always fails with DATA PROTECT / WRITE PROTECTED; unknown opcodes return CHECK CONDITION.
- **Lifecycle and unload:** `devcon remove` removes the device and stops the service; reinstall recreates the disk. Driver Verifier (`/standard`) ran with `openraid.sys` loaded and the full read-only/pattern/write-refusal verification passed; `/reset` cleared verification.
- **Signing and lab scope:** only a self-signed lab test certificate and test-signing mode were used, in a disposable VM with Secure Boot off. The private key stays on the build host and is not in the repository. The spike is not a production driver, has no OpenRAID array logic or persistent data, and must be replaced before production signing. The production signing/attestation/WHCP route is documented in [`windows-driver-signing.md`](windows-driver-signing.md).

**Evidence:** [spike README validation results](../drivers/windows/openraid-storport/README.md), including Windows 11 Pro x64 build 26300.9457, install/enumeration output, pattern verification, Driver Verifier query, and unload/reinstall. The verification script had two test-harness issues found and fixed during validation: .NET's default 4 KiB stream buffer over-read past the end of the 16 MiB disk, and PowerShell boolean-operator output capture hid individual PASS lines; both are fixed in the committed script.

Outcome: no findings in the Phase 0 spike scope. Production review remains gated on the adapter, service, installer, production signing, and physical lane.

## Next review gates

- Entry to the platform-adapter phase: review the Windows named-pipe daemon host/service integration, the privileged storage service, audit log, and privilege separation before any write-capable platform adapter is built. The Unix control daemon and the read-only macOS identity-mapping package are covered by the addenda above.
- Before public beta and 1.0: review drivers and installers, update/notification paths, signing infrastructure, lab evidence, and closure of all Critical/High findings.

The triggers and cadence in [`threat-model.md`](threat-model.md) apply.
