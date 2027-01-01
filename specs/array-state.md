# OpenRAID array state and degraded-write policy

**Status:** Draft v1.0, implemented by `openraid-core` 0.1.0.

## Purpose

This document defines deterministic array phases, member states, import-evidence checks, and the write policy for degraded arrays. The state machine performs no disk I/O and does not read superblocks itself; it consumes evidence supplied by the platform/import layer.

## Array phases

| Phase | Meaning | Write access |
| --- | --- | --- |
| `Importing` | Member evidence is still being collected or reviewed | Read-only |
| `Clean` | All members are in sync | Read-write |
| `Degraded` | Enough members are in sync to serve data, but at least one is not in sync | Read-only by default; explicit override possible |
| `Rebuilding` | A degraded array is reconstructing one member | Read-only by default; explicit override possible |
| `Failed` | Available in-sync members cannot satisfy the geometry | Read-only; transitions require a new import |

`Failed` is terminal for the current machine. A caller must resolve the cause and perform a new import instead of trying to force live writes.

## Member states

| State | Meaning |
| --- | --- |
| `InSync` | Present, verified, and usable for reads/writes |
| `Rebuilding` | Present and being reconstructed; not yet counted as in sync |
| `Missing` | Not present |
| `Quarantined` | Present or formerly present but failed/aborted; excluded from use |
| `Stale` | Present but not trusted to match the array's current contents |

Only `InSync` members count toward availability. A `Rebuilding` member is present but not counted until the rebuild completes. `Missing`, `Quarantined`, and `Stale` members are not counted.

## Availability rule

For an array of `N` members:

| Level | Availability requirement |
| --- | --- |
| non-RAID, RAID 0 | All `N` members are `InSync` |
| RAID 1 | At least one member is `InSync` |
| RAID 4, RAID 5 | At least `N - 1` members are `InSync` |
| RAID 6, RAID 6+ | At least `N - 2` members are `InSync` |
| RAID 10 | Every mirror pair `(j, j + N/2)` has at least one `InSync` member |

If the requirement is met and any member is `Rebuilding`, the phase is `Rebuilding`. If the requirement is met, no member is rebuilding, and all members are `InSync`, the phase is `Clean`. Otherwise, if the requirement is met, the phase is `Degraded`. If the requirement is not met, the phase is `Failed`.

## Import evidence

The import layer supplies one `ImportEvidence` record for each present member:

```text
member_index    logical member slot, 0..N-1
generation      valid ODF superblock generation
array_uuid      128-bit array identifier from that superblock
```

`evaluate_import(geometry, evidence)` applies these rules before a writable machine is created:

1. **No evidence** is refused as `NoEvidence`.
2. **Out-of-range member index** is refused as `InvalidMember`.
3. **Zero generation or zero array UUID** is refused as `InvalidEvidence`.
4. **Two records for one member index** are refused as `DuplicateMember`. A duplicate is never resolved by trusting the newer record.
5. **Mixed array UUIDs** are refused as `SplitBrain`. No generation wins across different arrays.
6. The highest evidence generation becomes the candidate generation. Members at that generation are classified `InSync`; lower-generation members of the same array are classified `Stale`; unobserved member slots are `Missing`.
7. The candidate generation is accepted only if its `InSync` set satisfies the availability rule. If it does not, the verdict is `Failed`; the importer must not silently roll back to a lower generation.
8. If all members are `InSync`, the verdict is `Clean`; if availability holds but some members are missing or stale, it is `Degraded`.

The result is `ImportVerdict { generation, phase }`. A higher layer may then create an `ArrayMachine`, observe each member as `InSync`, `Stale`, or `Missing` according to that verdict, and complete the import.

Split-brain and ambiguous configurations are therefore fail-closed: mixed array UUIDs, duplicates, insufficient in-sync members at the highest generation, or missing evidence never produce a writable array.

## Runtime transitions

`ArrayMachine` starts in `Importing`. Each member must be observed exactly once before `complete_import`.

| Operation | Preconditions | Effect |
| --- | --- | --- |
| `observe_member` | Importing; member in range; not already observed; state not `Rebuilding` | Records observed state |
| `complete_import` | Importing; all members observed | Computes starting phase |
| `member_failed` | Not Importing/Failed; member `InSync` or `Rebuilding` | Member becomes `Quarantined`; phase recomputed |
| `member_departed` | Not Importing/Failed; member `InSync` or `Rebuilding` | Member becomes `Missing`; phase recomputed |
| `member_returned_stale` | Member `Missing` or `Quarantined` | Member becomes `Stale`; phase recomputed |
| `member_returned_in_sync` | Member `Missing`, `Quarantined`, or `Stale` | Member becomes `InSync`; phase recomputed |
| `begin_rebuild` | Phase `Degraded`; member `Missing`, `Quarantined`, or `Stale` | Member becomes `Rebuilding`; phase recomputed |
| `finish_rebuild` | Phase `Rebuilding`; that member `Rebuilding` | Member becomes `InSync`; phase recomputed |
| `abort_rebuild` | Phase `Rebuilding`; that member `Rebuilding` | Member becomes `Quarantined`; phase recomputed |
| `enable_degraded_writes` | Phase `Degraded` or `Rebuilding` | Enables the explicit override and records an event |
| `disable_degraded_writes` | Any phase | Clears the override and records an event if it was set |

An arrival against a member slot that is already present is a `DuplicateMember` error and leaves state unchanged. A departed or failed member cannot be silently reclassified as in sync without an explicit `member_returned_in_sync` verification or a completed rebuild.

Only one rebuild is active per array in this version. Starting a second rebuild while one is active returns `RebuildInProgress`; a member failure during rebuild can still move the array to `Failed`.

## Degraded-write override

- The default for `Degraded` and `Rebuilding` is `ReadOnly`.
- `enable_degraded_writes` is the only way to make either phase writable, and it records `DegradedWritesEnabled` in the machine's event history.
- The override is automatically cleared and logged as `DegradedWritesDisabled` when the array becomes `Clean` or `Failed`.
- `Importing` and `Failed` are always read-only.

The state machine records events; the host service is responsible for durable audit logging with timestamps and operator identity. No override is persisted across a process restart by this layer.

## Out of scope

- reading ODF superblocks and building `ImportEvidence`;
- write-intent journal records and replay ordering;
- rebuild byte ranges, progress, throttling, and I/O scheduling;
- multiple simultaneous rebuilds;
- authentication of the actor who enables degraded writes.

## Tests

The behavior above is covered by `crates/openraid-core/tests/state.rs`, including every level's clean import, degraded read-only default, override logging and auto-clear, incomplete/duplicate import, rebuild and failure transitions, stale members, duplicate arrivals, RAID 10 pair availability, and split-brain import evidence.

