# macOS DriverKit adapter design

**Status:** Draft v0.2 — design only; the issue #40 lock-order, callback-context, and race/leak/shutdown review is recorded below. The Phase 0 RAM-disk spike ([`spikes/macos-software-scsi/`](../spikes/macos-software-scsi/README.md)) validates the DriverKit software-controller path; the real adapter does not exist yet. This design depends on [ADR 0004](../docs/decisions/0004-macos-driverkit-data-plane.md) (Proposed).

## Purpose

Present OpenRAID arrays as virtual SCSI disks on macOS 27.3 or newer without a kernel extension. v1 targets Apple Silicon M-series Macs only; Intel Macs are out of scope. Users approve a DriverKit system extension in System Settings; they do not reduce boot security. The portable OpenRAID core remains the only storage engine.

## Components

| Component | Role | Privilege |
| --- | --- | --- |
| `OpenRAIDHost` app (`com.adamgreenwell.openraid`) | Activates/deactivates the DriverKit extension and shows status; activation/status-only, with no user-client connection | Unprivileged |
| `OpenRAIDVirtualDisk` dext | Software SCSI controller (`IOUserSCSIParallelInterfaceController`): reports targets/LUNs, parses SCSI CDBs, owns the request lifecycle, and exchanges I/O with the storage helper through a user client | DriverKit user space, entitlement-gated |
| Storage helper (`com.adamgreenwell.openraid.StorageHelper`, running the service daemon) | Opens member disks or image files, runs the portable OpenRAID core, serves SCSI requests from the dext through the user client, performs background jobs, and exposes the local control API | Least privilege needed for member-device access; runs as a service; carries `com.apple.developer.driverkit.userclient-access` |
| Portable core | ODF, mapping, parity, recovery, scrub, state machine | No OS access |

The dext must not implement RAID mapping or open member disks. The helper must not trust SCSI CDBs or lengths supplied by the dext without validating them, and the dext must validate every CDB before forwarding.

## Activation and LUN mapping

- The host app submits an `OSSystemExtensionRequest` for the dext bundle ID. The user approves it under **System Settings → General → Login Items & Extensions → Driver Extensions**.
- The dext creates a target (`UserCreateTargetForID`) and reports its LUNs. A LUN corresponds to one OpenRAID array; the helper owns the array-to-target/LUN mapping and tells the dext which LUNs exist and their capacity/block size.
- Capacity and logical block size are reported through SCSI INQUIRY, READ CAPACITY, and MODE SENSE. OpenRAID's core works in 4096-byte logical blocks; the SCSI layer may use a different logical block size (the spike uses 512-byte blocks). The adapter owns that translation and must reject misaligned or out-of-range requests.
- LUN creation, removal, and media-change behavior for hot-plug and array deletion are open items to validate after the single-LUN spike works.

## User-client boundary

The dext's user client is the only data path between the SCSI framework and the helper:

- The helper is the user-client process. Its bundle ID is `com.adamgreenwell.openraid.StorageHelper`; its distribution profile carries `com.apple.developer.driverkit.userclient-access` with the value `[com.adamgreenwell.openraid.VirtualDisk]` (the dext bundle ID). The host app `com.adamgreenwell.openraid` is activation/status-only and has no user-client entitlement. Apple's entitlement/provisioning request must include the helper bundle ID.
- Request metadata (target, LUN, task ID, CDB, direction, length, FUA option) and payload must cross the boundary with bounded sizes and explicit ownership. The initial implementation should prototype the user-client data path (copy-based or shared-memory) before committing to a transport shape; the Phase 0 spike has no user client.
- Every request carries the dext's task ID and target/LUN. The helper responds exactly once with status, bytes transferred, and any data-in payload. The dext validates task IDs, lengths, and status values, and discards replies for unknown, already-completed, canceled, or timed-out tasks.
- The dext verifies the connecting client's code signature and `userclient-access` entitlement; only the entitled helper may connect. The helper connects only to the expected dext service.

## Request ownership and lifecycle

1. The framework calls `UserProcessParallelTask` on the Default dispatch queue with a `SCSIUserParallelTask` and a completion action. The dext must not block this queue.
2. For requests with data, the dext calls `UserCopyDataBuffer(targetID, controllerTaskID, &buffer)` (available in DriverKit 27.3+). The returned `IOBufferMemoryDescriptor` is owned by the caller (+1). The dext maps the address range and uses only the reported length.
3. The dext validates the CDB (opcode, CDB length, LUN, LBA range, transfer length, direction) and creates an in-flight record keyed by `(targetID, controllerTaskID)`. If the request cannot be served, it completes with CHECK CONDITION and sense data without involving the helper.
4. The dext hands the request to the helper and returns `kSCSIServiceResponse_Request_In_Process` from `UserProcessParallelTask`. It must not call `ParallelTaskCompletion` synchronously inside `UserProcessParallelTask` for an asynchronous request.
5. When the helper replies (or a timeout fires), the dext completes the task on a completion dispatch queue via `ParallelTaskCompletion(completion, response)`. The completion callback and `ParallelTaskCompletion` must run on a queue other than the Default queue; target creation, which waits for probe I/O, must also be scheduled off the framework callback queues.
6. The dext releases the data buffer only after the completion callback has been invoked. The in-flight record is removed at that point. A late helper reply for an already-completed task is discarded; the dext never completes the same task twice.

### Request state machine and completion-once rule

Each record moves through `NEW -> VALIDATING -> IN_FLIGHT -> COMPLETING -> DONE`. `DONE` is the only terminal state; cancellation, timeout, helper failure, and deactivation are represented by terminal reasons recorded with it (`COMPLETED`, `CANCELLED`, `TIMED_OUT`, `FAILED`). A transition into `DONE` is the single completion grant:

- exactly one path (helper reply, deadline timer, abort/reset, helper disconnect, or shutdown) wins the `DONE` transition under the task-table lock;
- every other path observes `DONE` and drops its reply or notification without touching the record's buffer or action;
- the winner removes the record from the live table, then invokes `ParallelTaskCompletion` exactly once on the completion queue;
- the completion block releases the retained `IOBufferMemoryDescriptor` and completion `OSAction` after `ParallelTaskCompletion` has returned, and only then releases the record;
- a valid zero-length transfer (for example TEST UNIT READY, or READ/WRITE with transfer length zero) still completes once with `fBytesTransferred = 0`; it is not an error and must not be retried internally.

Task identifiers are monotonically increasing 64-bit values and are never reused while a record is live. Lookup uses both target ID and task ID, so a stale or wrong-target reply cannot match a new request. The data buffer is retained by the record from the moment it is obtained until release after completion; no code touches the buffer after release, including error and shutdown paths.

### Lock order and shared state

The dext has one mutable shared structure, the in-flight table, protected by one short-held task-table lock. The contract is:

1. **Single dext lock, leaf only.** No other lock is acquired while the task-table lock is held, and the task-table lock is never held across a framework call, user-client call, allocation that may block, logging that may block, a wait/sleep, a dispatch sync, `ParallelTaskCompletion`, or buffer/action release.
2. **No operation under the lock.** Validation, `UserCopyDataBuffer`, user-client submission, helper waits, completion invocation, and buffer/action release all happen outside the lock. The lock only covers a table lookup, a state transition, a record insertion/removal, and reference-count bookkeeping.
3. **Immutable device state.** Capacity, block size, and the dext's storage allocation are fixed before task processing starts and are read without a lock. The helper's per-array state is not in the dext and is not covered by the dext lock.
4. **Helper lock order (to be implemented and tested).** If the helper uses locks, the only permitted nesting order is `registry lock -> per-array state lock -> member-handle lock`. Locks are never acquired in reverse. No member-device I/O, user-client receive/send, disk flush, allocation, or completion callback may run while an array or member lock is held. Shared state needed for I/O (immutable geometry, refcounted member handles, current epoch/generation) is snapshotted under the lock and used after releasing it.
5. **Per-array state serialization.** Mutating operations and ordered write/flush operations run through one serial per-array queue or equivalent serialization. Read I/O may run concurrently across stripes using immutable snapshots and refcounted handles, subject to a generation/epoch check before each member write and to the fixed queue-depth caps. Background rebuild/scrub work holds no array state lock across device I/O.
6. **Callback contexts.** Tables in the next section list which context enters each piece of code and what it may do. No completion callback acquires the task-table lock except to remove or transition its own record before releasing it, and no callback invokes another completion while holding a lock.

### Callback and queue contexts

| Context | Entry points | Allowed work | Prohibited in this context |
| --- | --- | --- | --- |
| Framework Default queue | `UserProcessParallelTask` | Read request metadata, copy/validate CDB, allocate and insert a record, submit asynchronously, return `Request_In_Process` | Blocking on helper I/O, synchronous `ParallelTaskCompletion`, sleeping, waiting on a lock held by another thread |
| Framework AuxiliaryQueue | Lifecycle callbacks such as `UserStartController`, `Stop` | Start/stop state transitions, schedule target creation and teardown work | Waiting for in-flight I/O to drain in the callback |
| Dedicated target queue | `UserCreateTargetForID` and probe wait | Create target and wait for probe I/O | Running on the Default or AuxiliaryQueue, which would deadlock framework callbacks |
| Completion queue | `ParallelTaskCompletion` invocation | Send completion, publish counters, release record/buffer/action | Waiting on device I/O, invoking framework callbacks that can re-enter synchronously |
| Deadline timer queue | Per-record timeout | Attempt the `DONE` transition, complete once if it wins | Device I/O or buffer release outside the normal completion path |
| User-client receive queue | Helper replies and disconnects | Validate target/task ID, transition record, dispatch completion work | Trusting helper-supplied lengths or status without validation |
| Helper I/O workers | Member reads/writes, parity, flush | Device I/O after releasing array/member locks, report exactly one reply per task | Holding array/member locks across device I/O or callbacks |
| Helper control/worker pool | Local control API and background jobs | Plan/apply and job work on per-array serial queues or snapshots | Blocking device I/O while holding array state locks |

### Queue depth, ordering, flush, cancel, and teardown

- **Queue depth and limits:** the dext reports a bounded maximum task count (`UserReportMaximumTaskCount`). Outstanding tasks, user-client messages, and helper queues all have fixed caps. When a cap is reached, new tasks complete with a retryable/appropriate SCSI error rather than growing without bound.
- **Flush and FUA:** SYNCHRONIZE CACHE(10/16) and the FUA bit on writes become explicit flush/ordered-write requests to the helper. The helper maps them to the OpenRAID write-intent/journal contract once that implementation exists; the dext must not claim durability it did not request.
- **Cancellation and resets:** `UserAbortTaskRequest`, `UserAbortTaskSetRequest`, `UserLogicalUnitResetRequest`, `UserTargetResetRequest`, and related callbacks mark affected in-flight records canceled, notify the helper, and complete each affected task once with the appropriate SCSI status. A reply that arrives after cancellation is discarded.
- **Timeouts:** each in-flight record has a deadline. If the helper does not respond in time, the dext completes the task with an error and marks the record timed out. The helper must still tolerate a late dext completion or reconnect.
- **Helper disconnect or crash:** all in-flight tasks fail with a clear SCSI status; the dext stops forwarding new requests until the helper reconnects. No buffer may be released twice and no completion may be dropped.
- **Shutdown and deactivation:** on `Stop`/deactivation the dext stops accepting new tasks, cancels or completes all in-flight tasks within a bounded time, drops the user-client connection, releases its task records, buffers, and queues, and lets the host app deactivate the extension. The helper closes its user-client connection and must not access dext memory afterwards.
- **System sleep/wake:** outstanding requests are failed or drained before sleep; the adapter must not assume the helper or member devices are available immediately after wake. This path is a qualification item, not yet tested.

## Design review: races, leaks, and shutdown

This section records the design-level review for issue #40. It is a review of the contracts above, not evidence that the adapter implementation satisfies them yet.

| Scenario | Required invariant | Design handling | Implementation evidence still required |
| --- | --- | --- | --- |
| Helper reply races with abort/timeout | One completion, no double release | Both paths attempt the single `DONE` transition under the task-table lock; loser drops its notification; winner completes on the completion queue | Stress tests for reply vs abort, reply vs timeout, and abort vs timeout |
| Late helper reply after completion | No access to released record or buffer | Completed record is removed from the live table; late reply fails lookup and is discarded; task IDs are not reused while live | Fault-injection test that delays a reply past completion and deactivation |
| Buffer lifetime across completion | Buffer released exactly once, after last use | Record owns the +1 `IOBufferMemoryDescriptor`; completion block invokes `ParallelTaskCompletion`, then releases buffer and action, then record; error paths before record insertion release immediately | Instrumented tests covering normal, malformed, timed-out, aborted, and helper-disconnect paths |
| Helper disconnect or crash with tasks in flight | Every task completes once and no new requests are forwarded | Receive queue marks helper unavailable, completes all live records as failed through the single-transition rule, rejects new tasks until reconnect | Reconnect test with queued, in-flight, and completing tasks |
| Target or LUN removal while I/O is active | Affected tasks abort, unaffected LUNs keep running | Remove/mark LUN under per-array serialization, abort matching live records, reject new requests for that LUN; helper invalidates its mapping | Hot-unplug test with concurrent read/write and flush |
| Allocation or copy failure | No leak and no stuck task | Allocate record before taking ownership, release partially acquired buffer/action on failure, complete with an appropriate error or return failure response before any async handoff | Fault-injection tests for allocation and `UserCopyDataBuffer` failures |
| Task ID wrap or stale reply | No cross-talk between requests | Monotonic 64-bit task IDs; key includes target ID and task ID; no reuse while a record is live | Long-running/reuse test with injected stale replies |
| Shutdown/deactivation with outstanding work | Bounded drain, no callbacks after free | Stop accepting tasks, cancel timers, fail remaining records through the single-transition rule, wait boundedly for completion blocks, release queues/records after callbacks finish | Repeated activation/deactivation under I/O; verify no outstanding records, leaked buffers, or post-free log entries |
| Zero-length WRITE or READ | Completes once with zero bytes, no internal retry | State machine treats zero-length as a normal successful transfer when validated; the spike's observed APFS loop is an open implementation defect to diagnose with the 0.1.5 diagnostics before this design is considered validated | M1 APFS format/read-write test and SCSI error-injection tests |
| Sleep/wake or helper restart | No completion lost or doubled | Drain/fail outstanding work before sleep; helper reconnect path shares the disconnect handling | Sleep/wake and helper-restart tests on the dedicated M1 |

Design-level outcome: no unresolved lock-order, ownership, or shutdown-shape blocker was identified in this review. The open items are implementation and stress-test evidence: DR-02 (user-client limits/authentication), DR-03 (buffer lifetime under cancellation/timeout/disconnect), DR-04 (CDB parser tests/fuzz), and the Phase 0 spike's zero-length WRITE behavior. Those remain open in [`docs/security-review.md`](../docs/security-review.md) and are tracked with the macOS adapter implementation issues.

### Phase 0 user-client protocol and async plan

The spike dext exposes a read-only, entitlement-gated `IOUserClient` with three synchronous selectors: 0 returns `OpenRAIDUserClientStatus` (protocol version, capacity, block size, block count, read-only flag); 1 `ReadSector` takes scalar `[lba, blocks]` (1-8 blocks) and returns the deterministic RAM-disk pattern; 2 returns `OpenRAIDUserClientTargetConfig` (target 0, LUN 0, one target and LUN, capacity, block size, read-only flag). Invalid/out-of-range reads, writes, and unknown selectors are rejected. The helper carries `com.apple.developer.driverkit.userclient-access` naming the dext; an unsigned helper is denied.

The production array path needs asynchronous member I/O. Before implementing it, define: explicit selector namespace and versioning; bounded in-flight request IDs and queue depth per target/LUN; completion delivery from the dext (`IOConnectAsyncMethod`/`AsyncCompletion`) and helper-side ownership of request buffers; cancellation/timeout semantics and late-reply discard; backpressure and error mapping to SCSI sense; and attach/detach/cancellation stress tests. Those contracts remain open under #43/#48 and the request-lifecycle design in this document.

**Implemented async selector pair (v0.1.12, teardown fix v0.1.13).** The three synchronous spike selectors remain unchanged. Selector 3 `ReadSectorsAsync` takes scalar input `[requestID, lba, blocks, delayMs]` and an async completion action; selector 4 `CancelRequest` takes scalar input `[requestID]`. The dext keeps one pending read per user-client instance: a second `ReadSectorsAsync` while one is pending returns `kIOReturnBusy`, and `CancelRequest` returns `kIOReturnNotFound` unless the request ID matches the pending request. Valid reads accept 1-8 blocks, in-range LBAs, and a delay up to 10000 ms; the completion is delivered through `AsyncCompletion` after the delay. Completion data is a 16-word array: request ID, status, LBA, blocks, payload length, then up to 88 payload bytes in words 5-15. Cancellation clears the pending record and completes it once with `kIOReturnAborted`; a still-queued timer wake is ignored by the pending-state check, and a stale wake cannot complete a newer request early because the handler compares the current uptime against the pending deadline and re-arms. Client `Stop` aborts any pending request and detaches the timer before canceling it, releasing the timer's final reference only from the cancel handler (releasing it in `free` races the asynchronous cancel callout and crashes the dext on close). The helper uses one persistent `IONotificationPort`/run-loop source for all `IOConnectCallAsyncScalarMethod` calls and exercises normal completion, cancellation, helper-side timeout then cancel, busy rejection, and exactly-once delivery; three consecutive live probe runs at v0.1.13 passed all checks with a stable dext PID. Helper v0.2.0 adds the supervised `serve` loop (user-client connect/validate, one-second status health poll, clean SIGINT/SIGTERM shutdown, and bounded reconnect backoff) plus the tested helper-side bounded request table (`AsyncRequestTable`, default 32 outstanding, completion-once); wiring the table to a dext request path is still open. The production target of 32 queued in-flight records per target/LUN, per-request buffer ownership, late-reply discard beyond one request, and stress tests remain open under #43/#48.

## SCSI command set

The adapter is expected to support at least: TEST UNIT READY, INQUIRY (standard and the VPD pages macOS asks for), REQUEST SENSE, READ CAPACITY(10/16), REPORT LUNS, MODE SENSE(6/10), START STOP UNIT, PREVENT/ALLOW MEDIUM REMOVAL, READ(10/16), WRITE(10/16), SYNCHRONIZE CACHE(10/16), and VERIFY(10) where applicable. UNMAP and WRITE SAME are optional and must be advertised truthfully. Unsupported or malformed commands return CHECK CONDITION with an ILLEGAL REQUEST sense key and a specific additional sense code; the helper never receives a request the dext could not validate.

## Safety and security

- Only trusted, signed code holds the DriverKit entitlements. The app and dext are Developer ID signed and notarized for distribution; development builds use development profiles and may require developer mode (and SIP off on a dedicated test Mac) until Apple grants the distribution entitlements.
- The user must approve the system extension. No kext, no Reduced Security, and no boot-time driver are involved.
- SCSI inputs are untrusted: validate CDB length, opcode, LUN, LBA range, transfer length, direction, and buffer size before any member I/O. Fail closed on overflow, truncated buffers, unknown target/LUN, or helper disagreement.
- Member-device identity and write protection checks stay in the helper and the shared plan/apply layer; the dext has no authority to write member disks directly. The read-only [`macos/OpenRAIDIdentity`](../macos/OpenRAIDIdentity/README.md) package implements stable identity mapping (IOKit/Disk Arbitration serial/WWN, capacity, interface, fingerprint, and BSD-object-to-member resolution) for the helper to consume; BSD names are session-local handles, never stored identity.
- Diagnostics must not echo member serials, paths, or data. Logging is rate-limited and redacts sensitive values.

## Open items

- Phase 0 spike result: approval, LUN discovery, format, read/write, remove. LUN discovery, APFS format, and 16 MiB read/write with remount checksum and volume verification pass on the dedicated M1 with v0.1.7; extension deactivation requires interactive administrator authorization and remains a supervised GUI removal step. Developer ID distribution entitlement is pending.
- Integrate `macos/OpenRAIDIdentity` (implemented) into the helper's discovery/import path and validate it against external hardware.
- User-client transport (copy vs shared memory), queue depth, and measured throughput/latency.
- Multi-LUN/target mapping and hot-plug/media-change behavior.
- Sleep/wake, helper restart, dext update, and member removal under load.
- Native macOS filesystem/disk-tool compatibility and the macOS 27.3 deployment floor.
- Security review of the helper, user client, and entitlement scope once designed; the helper bundle ID may need to be added to the entitlement grant.
- SCSI unmap/write-same and read-capacity block-size translation for 4096-byte core blocks.

## Review items

- [x] Design-level lock order, callback contexts, and race/leak/shutdown review recorded above (issue #40).
- [ ] Review the lock order and callback contexts against the actual implementation and test harness.
- [ ] Verify buffer ownership/release in both normal and cancellation paths under stress or a test harness where possible.
- [ ] Test that no completion is dropped or duplicated across helper timeout, disconnect, abort, and deactivation.
- [ ] Confirm the helper never blocks member I/O while holding array-state locks and that completion callbacks hold no locks.
- [x] Verify zero-length READ/WRITE completion behavior on the M1 spike and resolve the observed APFS loop: v0.1.7 raising the HBA limit to 256 segments / 1 MiB removed the malformed zero-length writes (ZeroReads=0, ZeroWrites=0 through the validation run).
