# OpenRAID read-only inspector

**Status:** Draft v1.0 — implemented by `openraid-inspect` 0.1.0. It opens inputs read-only and never imports, formats, mounts, or writes.

## Purpose

`openraid-inspect` describes ODF v1 member images or devices and the member sets they appear to form. It is for diagnosis and pre-recovery evidence collection. It is not an importer and does not authorize any write.

## What it reads

For each input path, the inspector reads the file/device size and exactly four 4096-byte blocks:

- head A at block 0;
- head B at block 1;
- tail A at `blocks - 2`;
- tail B at `blocks - 1`.

It applies the ODF copy-selection rules from [`odf-v1.md`](odf-v1.md): only valid copies are considered; the highest generation wins; duplicate copy ids, misplaced copy ids, or conflicting valid identities/geometry are ambiguous. No other block is read. Bytes are never written.

## Member status

| Status | Meaning |
| --- | --- |
| `member` | A valid, self-consistent superblock copy was selected |
| `unrecognized` | No superblock copy decoded successfully (not an ODF member or metadata is unreadable) |
| `ambiguous` | Conflicting, duplicate, or misplaced copies |
| `too_small` | Fewer than 64 blocks (the ODF minimum) |
| `not_block_aligned` | File size is not a multiple of 4096 |
| `read_error` | The path could not be opened or read |

For a recognized member the report includes array UUID, member UUID, a **4-byte fingerprint prefix**, geometry (level, members, stripe blocks), `member_blocks` from metadata, actual `file_blocks`, generation, selected copy id, valid-copy bit mask, and a `capacity_mismatch` flag when the file/device size differs from metadata.

The full 32-byte device fingerprint is deliberately not emitted. It is a hardware-derived identifier and is unnecessary for describing the member set. Serial numbers are never read. Member and array UUIDs remain full because they are the metadata identities needed to group and compare members.

## Array summary

Recognized members are grouped by `array_uuid`:

- geometry from the first member, plus `conflicting_geometry` if members disagree;
- expected members from geometry, observed member count, missing count, and unexpected count when more are present than geometry expects;
- generation minimum and maximum, and member UUIDs below the maximum (`stale_member_uuids`);
- duplicate member UUIDs within the group;
- aggregate `capacity_mismatch`.

The ODF superblock does not record a physical member index. The inspector therefore sorts members by UUID in summaries and cannot determine physical member order from metadata alone. Order must come from the platform's stable-identity mapping or the lab record. Do not infer parity/Q placement from the inspector's list ordering.

## Output and exit codes

Human output is a readable summary. `--json` emits a stable, deterministic JSON document with `tool`, `read_only: true`, `block_size`, `members`, and `arrays`. Strings are escaped; no timestamps or hostnames are included.

Exit codes:

- `0`: report produced (including unrecognized, ambiguous, too-small, or not-aligned inputs);
- `64`: usage error;
- `65`: at least one input could not be read (`read_error`).

## Safety properties

- No writes, ioctl mutations, imports, mounts, or formats.
- Only the four superblock copies are read; data blocks and filesystem contents are never opened for reading.
- Malformed or conflicting metadata is reported as a status, not repaired.
- Full device fingerprints are redacted; no serials or credentials are collected.
- A report is evidence, not a recovery decision. Follow [`docs/recovery-runbooks.md`](../docs/recovery-runbooks.md) before writing.

## Limitations

- The inspector does not execute a scrub, verify data/parity consistency, or read parity/data blocks. Use the scrub engine or a future inspector/scrub integration for that.
- It does not identify foreign filesystems/RAID formats; they appear as `unrecognized`.
- It cannot determine physical member order, missing member slots, or whether two members with different UUIDs belong to one physical array beyond matching `array_uuid` and geometry.
- It is not an importer and does not construct an `ArrayMachine` or change member states.

## Conformance evidence

`crates/openraid-inspect/tests/inspect.rs` covers recognized member fields, fingerprint redaction, unrecognized/ambiguous/small/unaligned inputs, capacity mismatch, missing/stale/duplicate/conflicting-geometry summaries, deterministic reports, read-only file preservation, CLI JSON/human output, and exit codes 0/64/65.

## Change log

| Version | Change |
| --- | --- |
| v1.0 | Initial read-only member-set inspector |
