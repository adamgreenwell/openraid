# OpenRAID deterministic simulator model

**Status:** Implemented by `openraid-sim` 0.1.0.

## Purpose

`openraid-sim` is the recording and fault-injection layer used to exercise OpenRAID state machines and recovery logic without physical disks. It models member devices, not a complete array controller; array-level I/O and write-intent replay are layered on top.

## Device model

Each `SimDisk` has:

- a stable byte store representing what survives a power loss;
- an ordered volatile write cache;
- a present/absent flag;
- a cache mode (`WriteBack` by default, or `WriteThrough`);
- scripted or seeded fault queues;
- an optional file backing that mirrors the stable store.

Reads return the stable bytes overlaid with pending writes in order. Overlapping pending writes are resolved by write order.

### Cache modes

- **WriteBack:** writes enter the volatile cache. They are visible to subsequent reads but are lost on crash unless flushed. `flush()` copies all pending writes to the stable store in order and synchronizes the file backing.
- **WriteThrough:** writes update the stable store immediately. No pending cache entry is created, so a crash does not need a flush to preserve them. A dirty file backing is synchronized on flush or crash.

### Crash and reboot

`crash(CrashOptions)`:

1. If `torn_write_bytes` is set and at least one pending write exists, the most recent pending write commits only that many leading bytes to the stable store. The rest of that write is dropped.
2. All remaining pending writes are discarded.
3. A file-backed stable store is synchronized.
4. The member becomes absent.

`power_off()` is a hard removal without a chosen torn write: pending writes are discarded and the member becomes absent. `power_on()` returns the member to service with stable-only contents.

This is deliberately conservative: dirty cache state never appears after a crash unless a torn prefix was explicitly chosen. The model does not simulate drive firmware behavior or arbitrary sector corruption; those are represented as future fault extensions.

## Fault injection

Fault classes:

| Fault | Effect |
| --- | --- |
| `Error` | Returns `ReadError` or `WriteError` for the current operation without mutation |
| `Timeout` | Returns `Timeout` without mutation |
| `Disappear` | Drops pending writes, clears present state, and returns `Disappeared` |
| `ShortWrite(bytes)` | A write accepts only a shorter prefix and returns that count (`Ok(n)` with `n < len`) |

Scripted faults are queued per operation with `schedule_read_fault` and `schedule_write_fault`. A queued fault is consumed by the next matching operation.

Faults can also be sampled from `FaultRates { seed, error_permille, timeout_permille, disappear_permille, short_write_permille }` using a SplitMix64 generator. For writes, classes are checked in the order error, timeout, disappear, short write. Reads skip the short-write class. The same seed and same operation sequence produce the same outcomes.

Zero-length reads and writes return immediately without consuming a fault. Out-of-bounds I/O returns `OutOfBounds`.

## File-backed disks

`SimDisk::new_file(path, blocks, block_size)` creates a zero-filled disk. `flush` and `crash` write the stable store to the file and synchronize it. `SimDisk::open_file(path, block_size)` loads that stable store into a new device; it never loads discarded pending writes.

The current implementation holds the simulated image in memory as well as writing the file, which is appropriate for unit tests and small conformance runs. It is not intended as a multi-gigabyte performance model.

## ODF integration

The simulator rejects a torn ODF superblock in the test suite: a full valid superblock is written through the cache, a crash tears the write, and the decoder reports `ChecksumMismatch`. This confirms that the on-disk checksum catches the failure mode at the boundary.

Future write-intent tests will use the same disk model with the interleavings listed in [`write-intent-journal.md`](write-intent-journal.md).

## Limitations

- One `SimDisk` is single-threaded; callers serialize operations.
- Fault rates are sampled per operation; there is no wall-clock timing, only synthetic timeout returns.
- Crash tearing affects only the latest pending write and only by committing a prefix.
- No bad-sector map, bit rot, or arbitrary byte flips are modeled yet.
- The simulator does not itself enforce write ordering or flush barriers; those are responsibilities of the array I/O engine and are what the tests are designed to verify.

