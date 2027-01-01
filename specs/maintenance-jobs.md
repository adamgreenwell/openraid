# OpenRAID certify, zero, and quick-zero maintenance jobs

**Status:** Draft v1.0 — implemented by `openraid-maintenance` 0.1.0 over a block-device trait, with plan/apply requests in `openraid-plan` and job state in `openraid-jobs`. Platform adapters and the control API are not wired yet.

## Purpose

OpenRAID exposes three distinct destructive maintenance operations. They have different effects and completion semantics:

| Operation | Target blocks | Effect | Completion means | Secure erase? |
| --- | --- | --- | --- | --- |
| **Certify** | Every block of the device (`0..N`) | Writes a deterministic per-block pattern | Every block was written, read back, and matched; a final flush succeeded; job progress reached the total | **No** |
| **Zero** | Every block of the device (`0..N`) | Writes zeros | Every block was written zero, read back as zero; a final flush succeeded; job progress reached the total | **No** |
| **QuickZero** | ODF head and tail metadata blocks only (`0..16` and `N-16..N`) | Writes zeros to reserved metadata | All 32 metadata blocks were zeroed and read back as zero; a final flush succeeded; job progress reached the total | **No** |

Certify and zero destroy the data area and metadata. Quick-zero invalidates ODF metadata while leaving data-area blocks untouched. None of these operations guarantees physical erasure, remapping of bad blocks, or protection against forensic recovery. APIs, output, and documentation must never label certify or quick-zero as a secure erase.

The deterministic pattern for certify is generated from a caller-supplied seed and the absolute block number. It is not secret and is used only to detect write/read path problems.

## Job integration

The caller creates a `JobKind::Certify`, `JobKind::Zero`, or `JobKind::QuickZero` job in `openraid-jobs`, starts it, and calls `run_maintenance`. The job's `total_units` must equal:

- device block count for certify and zero;
- 32 for quick-zero (head 16 + tail 16).

The runner reads `completed_units` and continues from there. Progress is reported after each verified block except the last; the final progress report (which moves the job to `Completed`) happens only after the final `flush()` succeeds. Progress is bounded and monotonic.

Pause and cancel are observed before each block. A paused or cancelled job returns `MaintenanceOutcome::Paused` or `Cancelled` with the completed unit count. A paused job can be resumed by resuming the job and calling the runner again; a checkpoint saved through `openraid-jobs` can be restored similarly. Throttled jobs return `ThrottleUnsupported`; rate limiting is left to the adapter scheduler, which can gate calls to the runner or device.

## Device contract

```rust
pub trait MaintenanceDevice {
    type Error;
    fn block_count(&self) -> u64;
    fn read_block(&mut self, block: u64, out: &mut [u8; 4096]) -> Result<(), Self::Error>;
    fn write_block(&mut self, block: u64, data: &[u8; 4096]) -> Result<(), Self::Error>;
    fn flush(&mut self) -> Result<(), Self::Error>;
}
```

The adapter owns real device access and must ensure the target is the intended, authorized device (stable identity and capacity checks) before exposing it. The runner uses fixed 4096-byte blocks. A read-back mismatch is reported (`PatternMismatch` or `ZeroMismatch`), and the job is not marked completed. Device errors are returned unchanged as `MaintenanceError::Device`.

Quick-zero requires at least 64 blocks (the ODF minimum). Certify and zero require at least one block. Layout violations are `LayoutError::DeviceTooSmall` before any write.

## Plan/apply integration

`openraid-plan` supports `CertifyDevice`, `ZeroDevice`, and `QuickZeroDevice` requests for an **unassigned, in-sync member**:

- the member must not belong to any array and must be present (`InSync`);
- certify and zero list one `WholeDevice` affected range (`0..member_blocks`);
- quick-zero lists the two ODF metadata ranges (`0..16`, `N-16..N` in absolute member blocks);
- warnings always include `NotSecureErase`; certify/zero add `DeviceDataWillBeOverwritten`, quick-zero adds `OdfMetadataWillBeClearedByQuickZero`;
- applying the plan resets the unassigned member's observed generation to 0 and bumps the world revision, so the approval cannot be replayed.

The maintenance runner does not itself verify that a plan was approved; the daemon/adapter must only call it after the corresponding plan has been approved by `openraid-plan` (and after stable-identity and capacity checks pass).

## Support reports

`openraid-inspect` includes a support-report generator (`SupportReport`, `SupportJob`, `Redactor`). A report assembled from an inspection and job summaries:

- replaces original input paths with session-local labels (`member-1`, `member-2`, ...);
- never includes a `path` field;
- emits only the 4-byte device-fingerprint prefix, not the full hardware fingerprint;
- redacts caller-supplied known serials from notes;
- redacts credential assignments (`password`, `secret`, `token`, `api_key`, `authorization`, etc.), `Bearer` tokens, private-key blocks, and path-like tokens in notes.

Redaction of free-form notes is best-effort text hygiene, not a guarantee against a determined secret embedded in an unusual format. Collect only necessary notes. Structured data is generated from ODF metadata, not arbitrary logs, and no credentials are read.

## Errors

`MaintenanceError`: `Layout(LayoutError)`, `UnknownJob`, `JobKindMismatch`, `JobTotalMismatch`, `ThrottleUnsupported`, `JobNotRunning`, `Device(E)`, `PatternMismatch { block }`, `ZeroMismatch { block }`, `Job(JobError)`.

`PlanError` / `ApplyError` rules are defined in [`plan-apply.md`](plan-apply.md).

## Safety properties

- Certify, zero, and quick-zero are separate, explicitly named operations with distinct block scopes and completion criteria.
- No operation is represented as a secure erase.
- Completion is reported only after read-back verification and a successful flush.
- A paused/cancelled run stops before the next block and does not claim completion.
- Write errors, read errors, mismatches, and flush failures abort without marking the job completed.
- Plan/apply validation restricts device maintenance to unassigned, in-sync members, with mandatory not-secure-erase warnings and single-use approval.

## Limitations and pending work

- No platform block-device adapter or control API is implemented yet. The device trait is exercised with an in-memory test device and `SimDisk` simulation.
- Certify performs one write/read/flush pass; it does not perform media-level ECC/readability stress or multiple passes.
- Zero/quick-zero write zeros; they do not guarantee physical erasure of remapped sectors or SSDs.
- Scheduler-level throttling, job pause/cancel initiation from a control client, durable audit of maintenance execution, and array-member maintenance are adapter/control-plane work.
- The support report is a generator; no `openraid-support` CLI or log collector is included.

## Conformance evidence

- `crates/openraid-maintenance/tests/maintenance.rs`: distinct kinds and not-secure-erase property, deterministic certify pattern, zero/quick-zero target effects, read-back mismatch, write error, flush error, pause/resume/cancel, resume from partial progress, throttle rejection, job kind/total errors, and SimDisk quick-zero/write-fault integration.
- `crates/openraid-plan/tests/plan_apply.rs`: maintenance plan observations, ranges, warnings, apply/generation reset, attached/missing/invalid member refusal.
- `crates/openraid-inspect/tests/support.rs`: serial, credential, private-key, and path redaction; support report omits paths and full fingerprints and includes labels, arrays, jobs, and redacted notes.

## Change log

| Version | Change |
| --- | --- |
| v1.0 | Initial certify, zero, quick-zero, and support-report semantics |
