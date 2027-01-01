# OpenRAID write-intent journal and crash-consistency model

**Status:** Design accepted for ODF v1. The journal record codec and recovery driver are not implemented yet; the simulator model in [`simulator.md`](simulator.md) provides the crash and fault primitives they will use.

## Problem

Updating a RAID 4/5/6/6+ stripe writes multiple member blocks. A power loss can leave new data with old parity, or new parity with only part of the data. The journal guarantees that after recovery, every parity block is consistent with the data blocks that survived, or the array refuses automatic recovery and remains read-only.

Mirrors (RAID 1 and RAID 10) do not have parity and do not use this journal for ordinary writes. Each mirrored block remains readable data even if its copies differ; rebuild or resync handles the lagging copy. RAID 0 and non-RAID have no consistency metadata to repair.

## Journal placement

ODF v1 reserves 16 blocks at the start and 16 at the end of every member. Superblock copies occupy blocks 0, 1, `N-2`, and `N-1`. The first eight slots of the remaining reserved regions form the journal:

| Slot | Head copy block | Tail copy block |
| ---: | ---: | ---: |
| 0 | 2 | `N - 16` |
| 1 | 3 | `N - 15` |
| 2 | 4 | `N - 14` |
| 3 | 5 | `N - 13` |
| 4 | 6 | `N - 12` |
| 5 | 7 | `N - 11` |
| 6 | 8 | `N - 10` |
| 7 | 9 | `N - 9` |

The remaining 12 reserved blocks (head 10–15 and tail `N-8`..`N-3`) stay reserved for future metadata. A journal slot is independent; two copies protect against a torn or lost copy.

## Journal record

Each copy is one 4096-byte block, little-endian:

| Offset | Size | Field | Requirement |
| ---: | ---: | --- | --- |
| 0 | 8 | `magic` | ASCII `ORJRNL1` followed by NUL (`4f 52 4a 52 4e 4c 31 00`) |
| 8 | 2 | `version_major` | `1` |
| 10 | 2 | `version_minor` | `0` |
| 12 | 4 | `record_size` | `4096` |
| 16 | 8 | `sequence` | Non-zero per-slot sequence |
| 24 | 16 | `array_uuid` | Must match the array |
| 40 | 8 | `stripe` | Logical stripe number being updated |
| 48 | 1 | `state` | `0` = Clear, `1` = Pending |
| 49 | 3 | reserved | Zero |
| 52 | 4 | `flags` | Zero in v1 |
| 56 | 4036 | reserved | Zero |
| 4092 | 4 | `checksum` | CRC32C of bytes `0..4092` |

A valid Clear record has no pending operation for its slot. A valid Pending record means the stripe update may not have reached a consistent data/parity state.

## Sequence and copy selection

Each slot has two copies. For each copy, discard it if it fails magic, version, size, checksum, reserved-byte, state, or `array_uuid` validation.

- Neither copy valid: the slot is empty/uninitialized.
- One copy valid: that copy wins.
- Both copies valid with different sequences: the higher sequence wins.
- Both copies valid with the same highest sequence but different bytes: the slot is **ambiguous**. Recovery fails closed.

`state` at the highest valid sequence determines whether the slot is Clear or Pending. Lower-sequence copies are historical and are never replayed.

All writes to a slot use a strictly higher sequence. A sequence is never reused, including after Clear.

## Writer protocol

A writer serializes updates to one stripe at a time.

1. **Reserve a slot.** Choose the lowest-index slot whose selected state is Clear. Compute `sequence = highest valid sequence in that slot + 1` (or 1 when neither copy is valid). Write a Pending record to the head copy and flush it. Write the same Pending record to the tail copy and flush it.
2. **Write data.** Only after both Pending copies are flushed, write the affected data blocks. For a partial stripe, first read the unchanged data blocks and compute the final data image. Write changed data blocks to their data members and flush them.
3. **Write parity.** Recompute P and Q from the final data image, write the parity members, and flush them.
4. **Clear.** Write a Clear record with `sequence + 1` to the head copy and flush it. Write the same Clear record to the tail copy and flush it.
5. **Acknowledge.** Return success only after both Clear copies are flushed. If any I/O or flush step fails, do not clear the intent; fail the request and leave recovery to the import/recovery path.

If a crash occurs after step 1a but before step 1b is flushed, no data write has started. Recovery may see a valid Pending head copy and recompute parity from unchanged data; this is harmless. If a crash leaves a Pending record after both copies were flushed, recovery recomputes parity from surviving data. If a crash loses a Clear copy, the older Pending copy causes an idempotent recomputation.

Writes must not be acknowledged based on the volatile simulator cache. Every “flush” above is a real storage flush barrier; the array engine may acknowledge only after the final Clear flush returns.

## Recovery protocol

Recovery runs before the array accepts normal I/O after an unclean shutdown.

1. Read both copies of all eight slots.
2. Reject the array if any slot is ambiguous, if a selected array UUID does not match, or if one stripe appears Pending in more than one slot.
3. For every Pending selected record, require all data members of that stripe to be present and readable. If any data member is missing, unreadable, or returns an I/O error, fail closed: the array becomes read-only/Failed and no automatic parity reconstruction is attempted.
4. Read all data blocks for the stripe, recompute P and Q from the recovered data image, write the parity blocks, and flush them.
5. Clear the intent with the two-copy Clear protocol and flush it.
6. After all Pending records are cleared, continue import and normal state-machine processing.

Replay is idempotent because parity is recomputed from the data image rather than from prior parity. Recovery never invents a data block; it only brings parity into agreement with data that survived. Unacknowledged logical writes may be partially visible at the filesystem level, as with any storage device; the filesystem's own journaling handles that layer.

## Failure interleavings the simulator must explore

Using [`SimDisk`](simulator.md) with its write-back cache and torn-write option:

1. Crash before either Pending copy is stable.
2. Crash after the Pending head copy is stable but before the tail copy or any data write.
3. Crash after both Pending copies are stable but before data writes.
4. Crash during data writes, including a data block with a torn prefix.
5. Crash after some, but not all, parity writes.
6. Crash after all data and parity writes flush but before the Clear write starts.
7. Crash after only the Clear head copy is stable.
8. Crash after both Clear copies are stable.
9. Crash with one torn journal copy alongside a valid copy.
10. Deliberately produce two valid highest-sequence copies that disagree; recovery must refuse.
11. Leave a Pending record and remove a data member; recovery must fail closed.
12. Exercise multiple Pending stripes across different slots, then recover all of them.
13. Lose either the head or tail copy of a slot; the surviving copy must still decide.

Each interleaving should be checked with an independent parity recomputation, and the test must assert that no acknowledged write is lost and no array becomes writable while an unresolved intent remains.

## Limits in v1

- Eight journal slots allow at most eight concurrent in-flight stripe updates.
- A Pending intent plus a missing data member is not resolved automatically.
- The journal does not make multi-stripe transactions atomic. It preserves per-stripe parity consistency.
- The journal does not cover metadata changes that alter the array geometry; such changes require a separate migration design.
- CRC32C is a corruption check, not authentication.

