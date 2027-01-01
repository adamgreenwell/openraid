# OpenRAID RAID mapping and parity semantics

**Status:** Draft v0.1, implemented by `openraid-core` 0.1.0. This document defines the pure mapping and parity layer; the ODF v1 metadata envelope is a separate specification.

## Scope and terms

This specification fixes the logical-to-member mapping and parity equations so the portable core, the independent oracle, and future platform adapters agree.

| Symbol | Meaning |
| --- | --- |
| `N` | Number of physical members in one array |
| `k` | Number of independent logical data streams per stripe |
| `S` | Stripe unit size in logical blocks; a positive power of two |
| `L` | A logical block address (LBA) in units of one 4096-byte logical block |
| `s` | Stripe number, starting at zero |
| `D_j` | Data block for logical data slot `j` in the current stripe, where `0 <= j < k` |
| `P`, `Q` | Single and double parity blocks |

`N` is limited to 255 so every Q coefficient remains in GF(2^8). The core currently exposes 4096-byte logical blocks. A future format may revisit block size, but the mapping equations are independent of the byte width.

## Supported layouts

| Level | Minimum `N` | Data streams `k` | Parity blocks | Data placement |
| --- | ---: | --- | ---: | --- |
| non-RAID | 1 | 1 | 0 | The only member |
| RAID 0 | 2 | `N` | 0 | Every member; data slot `j` is member `j` |
| RAID 1 | 2 | 1 | 0 | Every member holds an identical copy |
| RAID 4 | 3 | `N - 1` | 1 | Data slots `0..k-1` on members `0..k-1`; P on member `N-1` |
| RAID 5 | 3 | `N - 1` | 1 | P rotates; see below |
| RAID 6 | 4 | `N - 2` | 2 | P and Q rotate together; see below |
| RAID 6+ | 4 | `N - 2` | 2 | Data slots on members `0..k-1`; P on `N-2`; Q on `N-1` |
| RAID 10 | 4, even | `N / 2` | 0 | Data stream `j` is mirrored on members `j` and `j + N/2` |

`N` is the only member count for non-RAID and must be one. RAID 10 requires an even member count of at least four.

### Stripe rotation

All modulo operations below use the full member count `N`.

- **RAID 4:** P is always on member `N-1`. Data slot `j` is on member `j`.
- **RAID 5:** P is on member `s mod N`. Data slot `j` is on member `(p + 1 + j) mod N`.
- **RAID 6:** P is on member `p = s mod N`; Q is on member `q = (p + 1) mod N`. Data slot `j` is on member `(p + 2 + j) mod N`.
- **RAID 6+:** Data slot `j` is on member `j`; P is on member `N-2`; Q is on member `N-1`.

The mappings are intentionally OpenRAID-specific. They are not a claim of compatibility with any other RAID implementation or on-disk format.

## Logical block mapping

For any geometry with `k` data streams and stripe size `S`:

```text
payload_blocks_per_stripe = k * S
s      = floor(L / payload_blocks_per_stripe)
u      = L mod payload_blocks_per_stripe
slot   = floor(u / S)
in_unit = u mod S
```

`slot` is the logical data-slot index. A physical copy lives at member block
`s * S + in_unit`. Which member(s) hold that copy depends on the level and rotation. For mirrors, every copy uses the same member block offset.

**Addressing note:** block addresses in this specification, in `Geometry` mapping helpers, and in range-plan extents are **data-area-relative** (starting at zero for the first data block). ODF v1 places the data area at absolute member block 16 (`data_start_block`), so a platform adapter adds the member's data start block before issuing device I/O. The ODF capacity calculation (`member_blocks - 32` data blocks) is the same quantity used as the member capacity input here.

Example: RAID 5, four members, `S = 2` has `k = 3` and six payload blocks per stripe. LBA 0 maps to stripe 0, slot 0, in-unit 0, on member 1 (P is member 0). LBA 6 maps to stripe 1, slot 0, in-unit 0, on member 2 (P is member 1).

## Capacity

For a member with `B` usable 4096-byte blocks after format metadata is excluded:

```text
complete_stripes = floor(B / S)
usable_blocks    = complete_stripes * k * S
```

Incomplete trailing stripe units are excluded from logical capacity and must be accounted for by the ODF formatter or reported separately. For RAID 1, `k = 1`; for RAID 10, `k = N/2`; for parity levels, `k` is the data-member count in the table above.

## Parity code

Parity is defined bytewise in GF(2^8) using the primitive polynomial
`x^8 + x^4 + x^3 + x^2 + 1` (`0x11d`) and generator `alpha = 0x02`.

Let `c_j = alpha^j` for logical data slot `j`. Then:

```text
P = D_0 XOR D_1 XOR ... XOR D_(k-1)
Q = (c_0 * D_0) XOR (c_1 * D_1) XOR ... XOR (c_(k-1) * D_(k-1))
```

RAID 4 and RAID 5 store P only. RAID 6 and RAID 6+ store both P and Q. Coefficients are attached to logical data slots, not physical member numbers, so rotated layouts remain decodable.

Small example with two one-byte data blocks:

```text
D_0 = 0x01, D_1 = 0x02
P   = 0x03
Q   = (1 * 0x01) XOR (2 * 0x02) = 0x01 XOR 0x04 = 0x05
```

For multi-byte blocks the equations apply independently at every byte position.

## Recovery rules

An array with one parity block can tolerate one missing member in a stripe. An array with two parity blocks can tolerate any two missing members in a stripe. Missing parity members count toward that limit.

- **No data missing:** recompute whichever parity blocks are absent (or verify and rewrite them).
- **One data block missing, P available:** recover `D_j` by XORing P with all other present data blocks.
- **One data block missing, P missing, Q available:** subtract the other data contributions from Q and multiply by the inverse of `c_j`.
- **Two data blocks missing, both P and Q available:**

```text
A = P XOR (XOR of all present D_i)
B = Q XOR (XOR of c_i * D_i for all present i)

D_l = (B XOR (c_j * A)) / (c_j XOR c_l)
D_j = A XOR D_l
```

where `j` and `l` are the two missing data-slot indices.

Mirror levels use copy selection rather than parity: RAID 1 can copy from any surviving member, and RAID 10 can copy from the surviving member of a mirror pair. If every member of a REQUIRED mirror pair is gone, the stripe is unrecoverable. RAID 0 and non-RAID have no recovery path.

Any request beyond the level's erasure limit must fail explicitly. A decoder must never return partially reconstructed bytes as if they were valid data.

`Geometry::recover_mirror_block` exposes mirror copy selection directly for RAID 1 and RAID 10. The caller supplies one entry per mirror copy in member order. Every present copy must have the same length; the first present copy is returned, and a zero-length block is valid. If every copy is absent the block is unrecoverable (`TooManyErasures`). A copy count that does not match the geometry is rejected (`CopyCountMismatch`), and non-mirror levels are rejected (`NotMirrorLevel`). Recovery never fabricates bytes from a missing copy.

`Geometry::recover_mirror_block_into` and `Geometry::recover_parity_stripe_into` provide the same recovery into caller-owned buffers with no allocation; the latter is used by the freestanding C ABI and accepts the block length explicitly so zero-length data is representable. Output lengths are validated before any recovery arithmetic, and a failed call never reports partially recovered data as success. The owned `recover_parity_stripe` convenience function builds on the caller-buffer implementation.

## Range plans

A range plan is a side-effect-free description of the member blocks touched by a logical range. It is the input to a later read/write driver, not an operation itself. Given a start `lba` and `block_count` in logical blocks, and an access kind of `read` or `write`, `Geometry::plan_range` walks the logical range stripe by stripe and data slot by data slot.

For each intersected data slot, the plan emits one extent per mirror copy. An extent names the member, the starting block on that member (`stripe * S + offset_within_stripe`), the number of blocks covered, and the role `Data`. Extents appear in ascending stripe order, then ascending data-slot order, then in the level's copy order. Copies of the same data may therefore appear as separate extents on different members.

For a `write`, after the data extents of each touched stripe the plan appends the full stripe unit of every parity block for that stripe, in the order P then Q, with role `ParityP` or `ParityQ`. The parity extent is always `S` blocks long even when the logical write covers only part of a stripe unit, because the driver must read-modify-write or recompute the parity block. A `read` never includes parity extents.

The plan is anchored at the requested `lba` and `block_count`. A zero-length range returns an empty plan regardless of `lba`, including an `lba` equal to the usable capacity. Member capacity is checked separately by `Geometry::plan_range_checked`, which computes usable capacity for a member block count and rejects a range that ends beyond it with `RangeOutOfCapacity`; arithmetic overflow is reported as `ArithmeticOverflow`. `plan_range` itself validates arithmetic only.

Plan block counts are in 4096-byte logical blocks. `MemberRange::byte_range` and `RangePlan::byte_range` return the corresponding byte offset and length when both fit in `u64`, and report overflow rather than wrapping.

Range planning requires no member I/O and does not choose which mirror copy to read when healthy; it lists all copies so a caller can apply its own read policy. It also does not schedule or combine extents into larger I/O requests.

## Conformance vectors

`tools/oracle/oracle.py` is an independent Python implementation of this specification. Run it from the repository root to regenerate the committed vectors:

```bash
python3 tools/oracle/oracle.py
```

The Rust integration tests under `crates/openraid-core/tests/` compare the core against the generated mapping, capacity, parity, recovery, recovery-error, plan, and plan-error vectors. The vector corpus covers every level at minimum and larger member counts, multiple stripe sizes, parity rotation, one- and two-member loss where allowed, over-limit failures, zero-length and unaligned block widths, and deterministic range plans over aligned, unaligned, multi-stripe, zero-length, and out-of-capacity ranges.

Parameterized property tests in `crates/openraid-core/tests/properties.rs` exercise seeded combinations of geometry, block width (including zero), erasure pattern, mirror copy survival, and unaligned multi-stripe writes. They complement the oracle vectors rather than replacing them.

## Not specified here

This document does not yet define:

- ODF v1 superblock, member headers, metadata replicas, or checksum envelope;
- default stripe-unit size or format-time capacity reservation;
- write-intent journal records and flush ordering;
- physical block-size policy or host adapter interfaces.

Those belong to the ODF v1 and write-intent specifications that build on this layer.
