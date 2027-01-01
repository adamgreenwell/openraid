# OpenRAID long-running job semantics

**Status:** Draft v1.0 — implemented by `openraid-jobs` 0.1.0, including a file-backed checkpoint store. Transport, authentication, and actual work execution are not part of this crate. Control-API exposure is still pending.

## Scope

`openraid-jobs` owns the deterministic state of long-running operations: progress, pause, resume, cancel, failure, token-bucket throttling, checksummed checkpoints, restart restoration, per-array conflict prevention, and an ordered in-memory event stream. Platform adapters perform the actual work units and report progress; the manager does not read or write storage.

All time values are caller-supplied milliseconds. The manager never reads a wall clock.

## Jobs and states

`JobKind` values: `Scrub`, `Rebuild`, `Certify`, `Zero`, `QuickZero`. These names identify work to be executed by an adapter; the manager does not implement the work itself or claim that any zero/certify operation is a secure erase.

`JobSpec` contains a non-zero `array_uuid`, a kind, a non-zero `total_units`, and an optional `Throttle`. Creating a job assigns a monotonically increasing `JobId` starting at 1.

| State | Meaning | Allowed transitions |
| --- | --- | --- |
| `Queued` | Created but not started | start -> `Running`; cancel -> `Cancelled`; fail -> `Failed` |
| `Running` | Adapter may progress | progress (may complete); pause -> `Paused`; cancel -> `Cancelled`; fail -> `Failed` |
| `Paused` | Suspended; no progress accepted | resume -> `Running`; cancel -> `Cancelled`; fail -> `Failed` |
| `Cancelled` | Terminal | none |
| `Completed` | Terminal; `completed_units == total_units` | none |
| `Failed(reason)` | Terminal with a string reason | none |

Starting a paused job, resuming a running job, progressing a non-running job, or mutating a terminal job returns `InvalidState { job, state }`. Unknown ids return `UnknownJob`.

### Conflict prevention

At most one non-terminal job may exist per array. Creating a second job for an array with an active job returns `ConflictingJob { existing }`. Once the active job becomes terminal, a new job for that array is allowed. Multiple arrays may have jobs concurrently.

### Progress

`report_progress(job_id, completed_units, now_ms)` requires `Running`, requires `completed_units >= previous`, and requires `completed_units <= total_units`. Reaching `total_units` emits a `Progress` event and then a `Completed` event and moves the job to `Completed`.

## Throttling

An optional `Throttle { units_per_second, burst_units }` applies a deterministic token bucket. Both values must be non-zero. A job starts with `burst_units` tokens; `last_refill_ms` starts at creation time. Refill adds `floor(elapsed_ms * units_per_second / 1000)` tokens, capped at `burst_units`.

`available_budget(job_id, now_ms)` refills and returns the smaller of the available tokens and the remaining units. With no throttle it returns all remaining units. `report_progress` consumes tokens equal to the increase in completed units; exceeding the budget returns `ThrottleExceeded { allowed, requested }` without changing progress.

`start_job` and `resume_job` reset `last_refill_ms` to their timestamp; pause refills before pausing. Tokens and refill time are checkpointed, so throttling resumes consistently after restart.

## Events

The manager maintains an ordered in-memory `JobEvent` stream. Each event has a sequence starting at 1, timestamp, job id, array UUID, kind, and one of: `Created`, `Started`, `Progress { completed_units, total_units }`, `Paused`, `Resumed`, `Cancelled`, `Completed`, `Failed { reason }`, or `Restored { paused }`.

`events()` returns the full stream; `events_since(sequence)` yields events with a greater sequence. Event sequences are per-manager and are not persisted; after restore a new manager starts at sequence 1 and emits `Restored` events for restored active jobs. API/transport code is responsible for forwarding these events to clients and for durable audit logging; a transport must not fabricate job state that contradicts the manager.

## Checkpoints

A `JobCheckpoint` contains job id, array UUID, kind, total/completed units, state, throttle, tokens, refill time, creation time, and last-update time. `JobCheckpoint::encode()` produces a little-endian binary record:

```text
magic "ORJOB1\0\0" (8 bytes)
version u8 = 1
job_id u64
array_uuid 16 bytes
kind u8
total_units u64
completed_units u64
state u8 (1 Queued, 2 Running, 3 Paused, 4 Cancelled, 5 Completed, 6 Failed)
  if Failed: reason_len u32, UTF-8 reason bytes
has_throttle u8; if 1: units_per_second u64, burst_units u64
tokens u64
last_refill_ms u64
created_at_ms u64
last_update_ms u64
CRC32C u32 over all preceding bytes
```

`decode` validates magic, version, exact length, checksum, nonzero ids/units, completed <= total, known kind/state, valid throttle, token cap, UTF-8 reason, and that no trailing bytes remain. Any failure is `CorruptCheckpoint`.

`CheckpointStore` is the persistence abstraction: `save` inserts or replaces by job id; `load_all` returns all checkpoints. `MemoryCheckpointStore` is provided for tests and simple adapters.

`FileCheckpointStore` (enabled by the default `std` feature; use `--no-default-features` for the no_std core) stores one file per job in a directory, named `job-<16-hex-id>.chk`. A save encodes the checkpoint, writes and synchronizes a temporary `.tmp` file, then renames it into place. On platforms where rename cannot replace an existing file, the old `.chk` is removed and the rename retried. Loading ignores temporary and non-`.chk` files and validates every checkpoint with `JobCheckpoint::decode`; a corrupt file fails the load and therefore the restore. Directory synchronization is not performed by the store. A daemon must treat a failing save as a failure to checkpoint.

## Restore

`JobManager::restore(store)` loads all checkpoints:

- malformed checkpoints, duplicate job ids, or invalid numeric ranges -> `CorruptCheckpoint`;
- terminal jobs are not restored;
- two non-terminal checkpoints for the same array -> `ConflictingCheckpoints { array_uuid }`;
- a `Running` job is restored as `Paused` and emits `Restored { paused: true }`; the adapter must explicitly resume it, so a crash cannot silently continue an in-flight operation;
- `Queued` and `Paused` jobs keep their state and emit `Restored { paused: false }`;
- next job id is `max(restored and terminal checkpoint ids) + 1`, so ids are not reused even if the newest job was terminal.

## Safety properties

- One active job per array, including across restore.
- Progress is monotonic and bounded by the declared total.
- Running jobs do not silently resume after a restart; an operator or daemon policy must call resume.
- Checkpoints are checksummed and length-validated; corrupt state is refused.
- The manager performs no I/O and makes no claim about whether a job's work has storage side effects.

## Limitations and pending work

- The control API and event transport are not implemented, so job state cannot yet be exposed to remote clients or persisted to a durable event log.
- A database/key-value `CheckpointStore` adapter is not included; the trait, in-memory store, and file-backed store are provided.
- Job execution, real scrub/rebuild/certify/zero semantics, array-lock coordination outside the manager, and support-report redaction are separate work items.
- A crashed running job is conservatively restored as paused; adapters must reconcile any partially performed work using the operation's own intent/journal rules before resuming.

## Conformance evidence

`crates/openraid-jobs/tests/jobs.rs` covers lifecycle and event ordering, conflict release, pause/resume/cancel/fail transitions, deterministic token-bucket throttling and errors, checkpoint encode/decode and checksum corruption, restart restoration with Running -> Paused, terminal omission, id allocation, conflict detection, duplicate ids, malformed values, and store failures.

## Change log

| Version | Change |
| --- | --- |
| v1.0 | Initial job state, throttling, checkpoint, restore, and event semantics |
