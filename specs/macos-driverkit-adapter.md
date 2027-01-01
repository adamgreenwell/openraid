# macOS DriverKit adapter design

**Status:** Draft v0.1 — design only. The Phase 0 RAM-disk spike ([`spikes/macos-software-scsi/`](../spikes/macos-software-scsi/README.md)) validates the DriverKit software-controller path; the real adapter does not exist yet. This design depends on [ADR 0004](../docs/decisions/0004-macos-driverkit-data-plane.md) (Proposed).

## Purpose

Present OpenRAID arrays as virtual SCSI disks on macOS 27.3 or newer without a kernel extension. Users approve a DriverKit system extension in System Settings; they do not reduce boot security. The portable OpenRAID core remains the only storage engine.

## Components

| Component | Role | Privilege |
| --- | --- | --- |
| `OpenRAIDHost` app | Activates/deactivates the DriverKit extension, shows status, and launches or coordinates the storage helper | Unprivileged |
| `OpenRAIDVirtualDisk` dext | Software SCSI controller (`IOUserSCSIParallelInterfaceController`): reports targets/LUNs, parses SCSI CDBs, owns the request lifecycle, and exchanges I/O with the storage helper through a user client | DriverKit user space, entitlement-gated |
| Storage helper (`openraidd`) | Opens member disks or image files, runs the portable OpenRAID core, serves SCSI requests from the dext, performs background jobs, and exposes the local control API | Least privilege needed for member-device access; production helper runs as a service |
| Portable core | ODF, mapping, parity, recovery, scrub, state machine | No OS access |

The dext must not implement RAID mapping or open member disks. The helper must not trust SCSI CDBs or lengths supplied by the dext without validating them, and the dext must validate every CDB before forwarding.

## Activation and LUN mapping

- The host app submits an `OSSystemExtensionRequest` for the dext bundle ID. The user approves it under **System Settings → General → Login Items & Extensions → Driver Extensions**.
- The dext creates a target (`UserCreateTargetForID`) and reports its LUNs. A LUN corresponds to one OpenRAID array; the helper owns the array-to-target/LUN mapping and tells the dext which LUNs exist and their capacity/block size.
- Capacity and logical block size are reported through SCSI INQUIRY, READ CAPACITY, and MODE SENSE. OpenRAID's core works in 4096-byte logical blocks; the SCSI layer may use a different logical block size (the spike uses 512-byte blocks). The adapter owns that translation and must reject misaligned or out-of-range requests.
- LUN creation, removal, and media-change behavior for hot-plug and array deletion are open items to validate after the single-LUN spike works.

## User-client boundary

The dext's user client is the only data path between the SCSI framework and the helper:

- The helper connects with the bundle ID listed in the host/client `com.apple.developer.driverkit.userclient-access` entitlement. The current distribution request names the app bundle ID; if the storage helper is a separate bundle, its bundle ID must be added to the entitlement request before distribution, or the app must host the user-client connection and delegate I/O to the helper.
- Request metadata (target, LUN, task ID, CDB, direction, length, FUA option) and payload must cross the boundary with bounded sizes and explicit ownership. The initial implementation should prototype the user-client data path (copy-based or shared-memory) before committing to a transport shape; the Phase 0 spike has no user client.
- Every request carries the dext's task ID and target/LUN. The helper responds exactly once with status, bytes transferred, and any data-in payload. The dext validates task IDs, lengths, and status values, and discards replies for unknown, already-completed, canceled, or timed-out tasks.
- The helper authenticates the connecting client through its signature/entitlement; no other process may connect to the user client.

## Request ownership and lifecycle

1. The framework calls `UserProcessParallelTask` on the Default dispatch queue with a `SCSIUserParallelTask` and a completion action. The dext must not block this queue.
2. For requests with data, the dext calls `UserCopyDataBuffer(targetID, controllerTaskID, &buffer)` (available in DriverKit 27.3+). The returned `IOBufferMemoryDescriptor` is owned by the caller (+1). The dext maps the address range and uses only the reported length.
3. The dext validates the CDB (opcode, CDB length, LUN, LBA range, transfer length, direction) and creates an in-flight record keyed by `(targetID, controllerTaskID)`. If the request cannot be served, it completes with CHECK CONDITION and sense data without involving the helper.
4. The dext hands the request to the helper and returns `kSCSIServiceResponse_Request_In_Process` from `UserProcessParallelTask`. It must not call `ParallelTaskCompletion` synchronously inside `UserProcessParallelTask` for an asynchronous request.
5. When the helper replies (or a timeout fires), the dext completes the task on a completion dispatch queue via `ParallelTaskCompletion(completion, response)`. The completion callback and `ParallelTaskCompletion` must run on a queue other than the Default queue; target creation, which waits for probe I/O, must also be scheduled off the framework callback queues.
6. The dext releases the data buffer only after the completion callback has been invoked. The in-flight record is removed at that point. A late helper reply for an already-completed task is discarded; the dext never completes the same task twice.

The in-flight record table is protected by one short-held lock. The dext must not hold that lock while calling the user client, waiting for the helper, allocating, or invoking a completion callback. The helper owns per-array serialization; the dext holds no array state locks.

## Concurrency, ordering, and completion context

- **Framework queues:** Default (task callbacks), AuxiliaryQueue (lifecycle callbacks), a target queue (target creation/probe), and a completion queue are distinct. No framework callback blocks on helper I/O.
- **Helper threads:** the helper performs member-disk I/O and parity work on its own queues. It may process multiple SCSI requests concurrently subject to a bounded queue depth; per-array ordering points are defined by the helper (for example, flush/FUA ordering).
- **Queue depth and limits:** the dext reports a bounded maximum task count (`UserReportMaximumTaskCount`). Outstanding tasks, user-client messages, and helper queues all have fixed caps. When a cap is reached, new tasks complete with a retryable/appropriate SCSI error rather than growing without bound.
- **Flush and FUA:** SYNCHRONIZE CACHE(10/16) and the FUA bit on writes become explicit flush/ordered-write requests to the helper. The helper maps them to the OpenRAID write-intent/journal contract once that implementation exists; the dext must not claim durability it did not request.
- **Cancellation and resets:** `UserAbortTaskRequest`, `UserAbortTaskSetRequest`, `UserLogicalUnitResetRequest`, `UserTargetResetRequest`, and related callbacks mark affected in-flight records canceled, notify the helper, and complete each affected task once with the appropriate SCSI status. A reply that arrives after cancellation is discarded.
- **Timeouts:** each in-flight record has a deadline. If the helper does not respond in time, the dext completes the task with an error and marks the record timed out. The helper must still tolerate a late dext completion or reconnect.
- **Helper disconnect or crash:** all in-flight tasks fail with a clear SCSI status; the dext stops forwarding new requests until the helper reconnects. No buffer may be released twice and no completion may be dropped.
- **Shutdown and deactivation:** on `Stop`/deactivation the dext stops accepting new tasks, cancels or completes all in-flight tasks within a bounded time, drops the user-client connection, releases its task records, buffers, and queues, and lets the host app deactivate the extension. The helper closes its user-client connection and must not access dext memory afterwards.
- **System sleep/wake:** outstanding requests are failed or drained before sleep; the adapter must not assume the helper or member devices are available immediately after wake. This path is a qualification item, not yet tested.

## SCSI command set

The adapter is expected to support at least: TEST UNIT READY, INQUIRY (standard and the VPD pages macOS asks for), REQUEST SENSE, READ CAPACITY(10/16), REPORT LUNS, MODE SENSE(6/10), START STOP UNIT, PREVENT/ALLOW MEDIUM REMOVAL, READ(10/16), WRITE(10/16), SYNCHRONIZE CACHE(10/16), and VERIFY(10) where applicable. UNMAP and WRITE SAME are optional and must be advertised truthfully. Unsupported or malformed commands return CHECK CONDITION with an ILLEGAL REQUEST sense key and a specific additional sense code; the helper never receives a request the dext could not validate.

## Safety and security

- Only trusted, signed code holds the DriverKit entitlements. The app and dext are Developer ID signed and notarized for distribution; development builds use development profiles and may require developer mode (and SIP off on a dedicated test Mac) until Apple grants the distribution entitlements.
- The user must approve the system extension. No kext, no Reduced Security, and no boot-time driver are involved.
- SCSI inputs are untrusted: validate CDB length, opcode, LUN, LBA range, transfer length, direction, and buffer size before any member I/O. Fail closed on overflow, truncated buffers, unknown target/LUN, or helper disagreement.
- Member-device identity and write protection checks stay in the helper and the shared plan/apply layer; the dext has no authority to write member disks directly. The read-only [`macos/OpenRAIDIdentity`](../macos/OpenRAIDIdentity/README.md) package implements stable identity mapping (IOKit/Disk Arbitration serial/WWN, capacity, interface, fingerprint, and BSD-object-to-member resolution) for the helper to consume; BSD names are session-local handles, never stored identity.
- Diagnostics must not echo member serials, paths, or data. Logging is rate-limited and redacts sensitive values.

## Open items

- Phase 0 spike result: approval, LUN discovery, format, read/write, remove.
- Integrate `macos/OpenRAIDIdentity` (implemented) into the helper's discovery/import path and validate it against external hardware.
- User-client transport (copy vs shared memory), queue depth, and measured throughput/latency.
- Multi-LUN/target mapping and hot-plug/media-change behavior.
- Sleep/wake, helper restart, dext update, and member removal under load.
- Native macOS filesystem/disk-tool compatibility and the macOS 27.3 deployment floor.
- Security review of the helper, user client, and entitlement scope once designed; the helper bundle ID may need to be added to the entitlement grant.
- SCSI unmap/write-same and read-capacity block-size translation for 4096-byte core blocks.

## Review items

- Lock order and callback contexts above are reviewed against the actual implementation.
- Verify buffer ownership/release in both normal and cancellation paths under Miri-style stress or a test harness where possible.
- Test that no completion is dropped or duplicated across helper timeout, disconnect, abort, and deactivation.
- Confirm the helper never blocks member I/O while holding array-state locks and that completion callbacks hold no locks.
