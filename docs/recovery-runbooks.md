# OpenRAID recovery runbooks

These runbooks are for diagnosing a failed, degraded, or ambiguous OpenRAID member set. They are operator procedures, not automatic repairs. The inspector is read-only; no step here tells you to edit ODF metadata by hand.

> **Safe default:** stop writes, unmount or quiesce the volume, and do not run repair, format, or "fix" commands. A wrong write can turn a recoverable array into data loss.

## 0. Collect evidence first

1. Stop applications and unmount the filesystem if it is mounted. Do not write to any member.
2. Record the time, what happened, and which filesystem/volume was in use.
3. Identify member paths or images. Keep real serial numbers, hostnames, and paths out of public issues; keep them in the private lab/operations record.
4. Run the inspector read-only and save its output outside the array:

   ```bash
   cargo run -p openraid-inspect -- --json /path/to/member-a /path/to/member-b > inspection.json
   # or, from a built binary:
   openraid-inspect --json /dev/disk/by-id/<member> ... > inspection.json
   ```

   The inspector reads only the four superblock copies, emits only a fingerprint prefix, and never writes.
5. Preserve the output. If the array is business-critical, image the members read-only or take a verified backup before any write.

Evidence from the inspector covers metadata and copy selection. Data/parity consistency is a separate read-only scrub; do not run anything that writes to the array.

## 1. One member is "unrecognized"

**Signs:** `status: unrecognized` for one path; other members form an array.

**Meaning:** no valid ODF superblock copy was readable at that path. It may be the wrong device, a too-small/partitioned device, a failed or zeroed member, or metadata damage.

**Do:**

1. Confirm the path is the intended member using the private lab/device record and read-only `lsblk`/disk inventory. Check the inspector's `blocks`/`bytes` status if present.
2. Inspect the other members and note `missing_members` in the array summary.
3. Keep the unrecognized device untouched and labelled. Do not format it to "re-add" it.
4. If the array has enough remaining members, it may be readable degraded; keep it read-only until a replacement plan is reviewed.

**Do not:** format, zero, or write an ODF superblock by hand; treat a foreign filesystem as a member; continue writes based on a guess.

## 2. A member is "ambiguous"

**Signs:** `status: ambiguous`; the four copies contain duplicate, misplaced, or conflicting valid metadata.

**Meaning:** the member's own metadata is not self-consistent. This can follow interrupted metadata updates, manual copying, or corruption. The inspector will not choose a winner.

**Do:**

1. Make read-only copies of the four superblock blocks for analysis.
2. Compare with the other members' array UUID, generation range, and geometry.
3. Keep the member out of writes. Use a verified backup if the data is needed.
4. Escalate with the inspection report; do not "repair" by copying one superblock over another without a reviewed procedure.

## 3. Stale member

**Signs:** `stale_member_uuids` is non-empty; generations in the array differ.

**Meaning:** a member is behind the highest observed generation. It must not become authoritative by accident.

**Do:**

1. Record `generation_min`/`generation_max` and the stale member UUIDs.
2. Exclude stale members from writes. Import/re-admission is an explicit plan; a future rebuild/resync will refresh them.
3. If the stale member is the only copy of some data, stop and escalate before any write.

**Do not:** edit the generation field, copy metadata from another member by hand, or force a degraded write override.

## 4. Missing member or fewer observed members than expected

**Signs:** `missing_members > 0`.

**Meaning:** geometry expects more members than were supplied. Loss tolerance depends on the level:

- non-RAID and RAID 0: any missing member can mean data loss;
- RAID 1 and RAID 10: one failed member may be tolerated subject to pair placement;
- RAID 4/5: one missing member may be recoverable;
- RAID 6/6+: up to two missing members may be recoverable.

**Do:**

1. Confirm the correct member count and that all members are attached and readable.
2. Keep the array read-only. Run a read-only scrub only if the scrub reader is available and the adapter is configured not to write.
3. For a parity/mirror array with sufficient remaining members, prepare a reviewed rebuild plan and replacement member. Do not write until the plan is approved.
4. If the missing count exceeds the level's tolerance, stop; preserve remaining members and consult backups.

## 5. Duplicate member UUID or mixed geometry

**Signs:** `duplicate_member_uuids` or `conflicting_geometry: true`.

**Meaning:** two paths claim the same member UUID, or members with the same array UUID report different geometry. This is a split-brain/identity conflict.

**Do:**

1. Treat the set as ambiguous. Do not include both duplicates in a write or import.
2. Use the private device record to identify the original physical device; quarantine the copy.
3. Do not mix members from different geometries. Preserve all devices read-only.
4. Escalate with the report; do not "fix" by rewriting UUIDs.

## 6. Capacity mismatch

**Signs:** `capacity_mismatch: true`; a file/device size differs from metadata `member_blocks`.

**Meaning:** the device is truncated, was replaced by a different capacity, or is the wrong path. Tail superblock positions may not match the metadata.

**Do:** treat the member as suspect, exclude it from writes, and verify the intended device. Do not resize/partition it to match metadata.

## 7. Scrub reports parity or mirror mismatch

**Signs:** read-only scrub issues show `ParityMismatch` or `MirrorMismatch`.

**Meaning:** redundancy disagrees. The scrub does not decide whether the data or parity/copy is correct.

**Do:**

1. Preserve the scrub report and member images/backups.
2. For mirrors, identify which copy is trustworthy from backups, filesystem evidence, or a reviewed procedure; do not let software silently pick.
3. For parity, determine whether data or parity is wrong before any rewrite. Rewriting parity while data is corrupt would make the corruption consistent.
4. Keep writes off until a reviewed repair plan exists. Note that repair tools are not yet implemented in this release.

## 8. Degraded writes

Degraded arrays are read-only by default in the state machine. An explicit override exists for operators who accept the risk. Before enabling it:

1. Take a verified backup of critical data.
2. Understand that a second failure before rebuild can lose data.
3. Record who enabled it, when, and why. The override is cleared when the array fails.
4. Do not enable degraded writes merely because a disk is slow or a path briefly vanished.

## 9. After recovery

- Record what was found, what was changed, and the evidence (redacted before sharing).
- Replace any failed/quarantined member; update the private device register.
- Run a read-only scrub after a rebuild, then a reviewed verification before returning to normal service.
- Update the runbook if a new failure mode appeared.

## Escalation

Stop and ask for a second review when:

- more members are missing than the level can tolerate;
- any member is ambiguous or has duplicate/mixed identity;
- data and parity disagree and you cannot tell which is correct;
- recovery would require editing metadata, rewriting parity, or removing the last readable copy of a block;
- a write-capable array is already degraded and data is not backed up.

Report security issues privately per [`SECURITY.md`](../SECURITY.md); redact serials, hostnames, and personal data from public issues.

## Exercise evidence

The inspector and runbook decision points are exercised on generated, file-backed member images by `crates/openraid-inspect/tests/inspect.rs`: unrecognized, ambiguous, stale, missing, duplicate, conflicting-geometry, capacity-mismatch, and redacted output cases. Running these procedures on the physical lab lanes remains a supervised hardware-session gate.
