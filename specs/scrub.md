# OpenRAID scrub and verification semantics

**Status:** Draft v1.0 — implemented by `openraid-core` 0.1.0. This document defines read-only consistency verification over member data areas. It does not define repair, rebuild, or job scheduling.

## Scope

A scrub reads every complete stripe of a volume and checks whether the redundancy described in [`raid-semantics.md`](raid-semantics.md) is consistent. It is a diagnostic operation: it never writes, repairs, reallocates, or silently chooses between conflicting copies.

Platform adapters supply member reads and translate data-area-relative block addresses to absolute device addresses. ODF v1's data area begins at block 16, so an adapter adds the member's `data_start_block` before issuing I/O. The reader contract is:

```rust
pub trait DataAreaReader {
    type Error;
    fn read_blocks(
        &mut self,
        member: u16,
        start_block: u64,
        out: &mut [u8],
    ) -> Result<(), Self::Error>;
}
```

`start_block` is relative to the start of the data area. `out` is a stripe unit (`stripe_blocks * 4096` bytes). A reader must return an error rather than a short or partially filled buffer. A read error may represent a missing member, an I/O error, a timeout, or a failed transport; scrub reports it without guessing which.

## Stripes scanned

`data_blocks_per_member` is the usable data-area size per member in 4096-byte blocks. For ODF v1 this is `member_blocks - 32`. Complete stripes are `floor(data_blocks_per_member / stripe_blocks)`. Incomplete trailing stripe units contain no logical data and are not scanned. A data area with zero complete stripes is rejected as `NoCompleteStripe`.

For each complete stripe, the scrub reads the full stripe unit from every member role:

- **PARITY LEVELS (RAID 4, 5, 6, 6+):** every member is either a data member (one logical data slot) or P/Q. All data units and present parity units are read. If every data unit is readable, P (and Q for RAID 6/6+) is recomputed and compared byte-for-byte with stored parity. A difference is a `ParityMismatch` naming the stripe, parity kind, and parity member. The scrub does not decide whether the data block or the parity block is wrong.
- **MIRRORS (RAID 1, RAID 10):** every member is read. For each data slot, every readable copy is compared with the others. If at least two copies are readable and not all agree, a `MirrorMismatch` lists every readable member for that slot. No copy is declared correct.
- **NON-RAID and RAID 0:** every data stripe unit is read to check readability. There is no redundancy to compare; only read failures are reported.

## Issues

| Issue | Meaning |
| --- | --- |
| `ReadFailed { stripe, member, start_block }` | A member read failed for that stripe unit. `start_block` is data-area-relative. |
| `ParityMismatch { stripe, parity, member }` | Stored P or Q disagrees with parity recomputed from readable data. |
| `MirrorMismatch { stripe, data_slot, present_members }` | Readable mirror copies of one data slot disagree. All readable members are listed; none is chosen as authoritative. |
| `Unverified { stripe, reason }` | The stripe could not be fully checked. |

`UnverifiedReason` values:

- `MissingData`: at least one data unit could not be read, so parity cannot be verified.
- `MissingParity`: all data was readable but a required P or Q unit could not be read.
- `MissingCopy`: fewer than two mirror copies of a slot were readable.

Read failures are always reported individually. A stripe with a mismatch is classified as mismatched even if it also had a read failure; other stripes with only read failures or unverified checks are classified as incomplete.

## Report

`ScrubReport` contains:

- `stripes_scanned`: number of complete stripes in scope;
- `clean_stripes`: all required reads succeeded and all comparisons agreed;
- `mismatched_stripes`: stripes with at least one mirror or parity mismatch;
- `incomplete_stripes`: stripes with no observed mismatch that could not be fully verified;
- `issues`: ordered by stripe and member traversal; each issue is evidence.

`is_clean()` is true exactly when `issues` is empty. `has_mismatch()` is true when any stripe had a mirror or parity mismatch. `is_incomplete()` is true when any stripe was not fully verified. The three stripe counters always sum to `stripes_scanned`.

## What scrub deliberately does not do

- It does not repair a mismatch or rewrite parity.
- It does not choose between conflicting mirror copies or decide which data block caused a parity mismatch.
- It does not update metadata, generations, or member state.
- It does not run as a job, throttle, checkpoint, or resume. Those belong to the job manager and platform adapter.
- It does not read filesystem data or interpret filesystem structure.

Repair and rebuild must be separate, explicitly requested operations with their own validation and audit trail. A scrub result is an input to an operator or planner, not authorization to write.

## Conformance evidence

`crates/openraid-core/tests/scrub.rs` covers clean arrays, parity mismatches for P and Q, stored-parity corruption, mirror mismatches for RAID 1 and RAID 10, read failures, missing parity or copies, unredundant levels, trailing incomplete stripe units, and capacity rejection. `crates/openraid-sim/tests/scrub.rs` runs the same semantics over `SimDisk` storage and injects read faults and corruption.

## Change log

| Version | Change |
| --- | --- |
| v1.0 | Initial read-only scrub semantics |
