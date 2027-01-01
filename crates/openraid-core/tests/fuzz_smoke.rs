//! Deterministic mutation smoke tests for the ODF decoder and control inputs.
//!
//! The cargo-fuzz targets under `fuzz/` explore the same invariants with
//! libFuzzer. These stable-Rust tests run in the normal test job and under
//! Miri, and keep the invariant "accepted implies canonical" continuously
//! checked.

use openraid_core::{
    AccessKind, BLOCK_SIZE, FormatError, Geometry, RaidLevel, RangeRole, SUPERBLOCK_SIZE,
    Superblock, crc32c,
};

struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut value = self.0;
        value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        value ^ (value >> 31)
    }

    fn byte(&mut self) -> u8 {
        self.next_u64() as u8
    }
}

fn sample_superblock() -> Superblock {
    let geometry = Geometry::new(RaidLevel::Raid6, 5, 2).expect("valid geometry");
    Superblock::new(geometry, [0x11; 16], [0x22; 16], [0x33; 32], 1024, 7, 2)
        .expect("valid superblock")
}

fn reseal(block: &mut [u8; SUPERBLOCK_SIZE]) {
    let checksum = crc32c(&block[..SUPERBLOCK_SIZE - 4]);
    block[SUPERBLOCK_SIZE - 4..].copy_from_slice(&checksum.to_le_bytes());
}

fn assert_canonical(block: &[u8]) {
    if let Ok(value) = Superblock::decode(block) {
        let encoded = value.encode().expect("accepted superblock must re-encode");
        assert_eq!(&encoded[..], block, "accepted non-canonical superblock");
    }
}

#[test]
fn truncated_or_extended_inputs_are_rejected() {
    let block = sample_superblock().encode().expect("encode");
    for length in [0usize, 1, 7, 8, 135, 4095] {
        assert_eq!(
            Superblock::decode(&block[..length]),
            Err(FormatError::InvalidLength),
            "length {length}"
        );
    }
    let mut extended = [0u8; SUPERBLOCK_SIZE + 1];
    extended[..SUPERBLOCK_SIZE].copy_from_slice(&block);
    assert_eq!(
        Superblock::decode(&extended),
        Err(FormatError::InvalidLength)
    );
}

#[test]
#[cfg_attr(
    miri,
    ignore = "exhaustive mutation sweep is covered by the normal test job"
)]
fn single_byte_mutations_never_panic_and_never_accept_noncanonical_blocks() {
    let block = sample_superblock().encode().expect("encode");
    let positions = (0..136).chain((136..SUPERBLOCK_SIZE).step_by(29));
    for position in positions {
        for value in [0u8, 1, 0x7F, 0x80, 0xFF] {
            if value == block[position] {
                continue;
            }
            let mut mutated = block;
            mutated[position] = value;
            assert_canonical(&mutated);
        }
    }
}

#[test]
#[cfg_attr(
    miri,
    ignore = "exhaustive resealed sweep is covered by the normal test job"
)]
fn resealed_field_mutations_are_validated_or_canonical() {
    let block = sample_superblock().encode().expect("encode");
    let positions = (0..136).chain((136..SUPERBLOCK_SIZE - 4).step_by(31));
    for position in positions {
        for value in [0u8, 1, 0x7F, 0x80, 0xFF] {
            if value == block[position] {
                continue;
            }
            let mut mutated = block;
            mutated[position] = value;
            reseal(&mut mutated);
            assert_canonical(&mutated);
        }
    }
}

#[test]
fn reserved_region_bytes_are_rejected_after_resealing() {
    let block = sample_superblock().encode().expect("encode");
    for position in [136usize, 200, 4090, 4091] {
        let mut mutated = block;
        mutated[position] = 0x5A;
        reseal(&mut mutated);
        assert_eq!(
            Superblock::decode(&mutated),
            Err(FormatError::NonZeroReserved),
            "offset {position}"
        );
    }
}

#[test]
fn checksum_corruption_is_rejected() {
    let block = sample_superblock().encode().expect("encode");
    let mut mutated = block;
    mutated[SUPERBLOCK_SIZE - 1] ^= 1;
    assert_eq!(
        Superblock::decode(&mutated),
        Err(FormatError::ChecksumMismatch)
    );
    let mut mutated = block;
    mutated[2000] ^= 0x10;
    assert_eq!(
        Superblock::decode(&mutated),
        Err(FormatError::ChecksumMismatch)
    );
}

#[test]
#[cfg_attr(
    miri,
    ignore = "bulk pseudo-random sweep is covered by the normal test job"
)]
fn random_bytes_never_panic_and_accepted_blocks_are_canonical() {
    let mut rng = Rng(0x0DDF_00D5_1234_ABCD);
    let mut block = [0u8; SUPERBLOCK_SIZE];
    for iteration in 0..600 {
        for byte in &mut block {
            *byte = rng.byte();
        }
        if iteration % 97 == 0 {
            block[..8].copy_from_slice(b"OPENRAID");
        }
        assert_canonical(&block);
    }
    for _ in 0..300 {
        let length = (rng.next_u64() % 8192) as usize;
        let bytes: Vec<u8> = (0..length).map(|_| rng.byte()).collect();
        assert_canonical(&bytes);
    }
}

#[test]
#[cfg_attr(
    miri,
    ignore = "bulk generated round-trips are covered by the normal test job"
)]
fn metadata_round_trips_for_generated_superblocks() {
    let mut rng = Rng(0x5A17_BEEF_0102_0304);
    let levels: [(RaidLevel, &[u16]); 8] = [
        (RaidLevel::NonRaid, &[1]),
        (RaidLevel::Raid0, &[2, 4]),
        (RaidLevel::Raid1, &[2, 4]),
        (RaidLevel::Raid4, &[3, 5]),
        (RaidLevel::Raid5, &[3, 5]),
        (RaidLevel::Raid6, &[4, 6]),
        (RaidLevel::Raid6Plus, &[4, 6]),
        (RaidLevel::Raid10, &[4, 6]),
    ];
    let mut cases = 0usize;
    for (level, member_counts) in levels {
        for &members in member_counts {
            for stripe_blocks in [1u32, 2, 4] {
                let geometry =
                    Geometry::new(level, members, stripe_blocks).expect("valid geometry");
                for copy_id in 0..4u16 {
                    let mut array_uuid = [0u8; 16];
                    let mut member_uuid = [0u8; 16];
                    let mut fingerprint = [0u8; 32];
                    for byte in &mut array_uuid {
                        *byte = rng.byte();
                    }
                    for byte in &mut member_uuid {
                        *byte = rng.byte();
                    }
                    for byte in &mut fingerprint {
                        *byte = rng.byte();
                    }
                    array_uuid[0] |= 1;
                    member_uuid[0] |= 1;
                    fingerprint[0] |= 1;
                    let member_blocks = 64 + rng.next_u64() % 4096;
                    let generation = 1 + rng.next_u64() % 1_000_000;
                    let value = Superblock::new(
                        geometry,
                        array_uuid,
                        member_uuid,
                        fingerprint,
                        member_blocks,
                        generation,
                        copy_id,
                    )
                    .expect("valid generated superblock");
                    let block = value.encode().expect("encode");
                    assert_eq!(Superblock::decode(&block), Ok(value));
                    assert_canonical(&block);
                    cases += 1;
                }
            }
        }
    }
    assert!(
        cases >= 100,
        "expected broad metadata coverage, ran {cases}"
    );
}

#[test]
#[cfg_attr(miri, ignore = "bulk plan sweep is covered by the normal test job")]
fn control_inputs_never_panic_and_accepted_plans_stay_within_layout() {
    let mut rng = Rng(0xC0A7_2011_2233_4455);
    let mut cases = 0usize;
    let shapes: [(RaidLevel, &[u16]); 8] = [
        (RaidLevel::NonRaid, &[1]),
        (RaidLevel::Raid0, &[2, 4]),
        (RaidLevel::Raid1, &[2, 4]),
        (RaidLevel::Raid4, &[3, 5]),
        (RaidLevel::Raid5, &[3, 5]),
        (RaidLevel::Raid6, &[4, 6]),
        (RaidLevel::Raid6Plus, &[4, 6]),
        (RaidLevel::Raid10, &[4, 6]),
    ];
    for iteration in 0..4000 {
        let (level, member_counts) = shapes[(rng.next_u64() % 8) as usize];
        let members = member_counts[(rng.next_u64() % member_counts.len() as u64) as usize];
        let stripe_blocks = [1u32, 2, 4][(rng.next_u64() % 3) as usize];
        let geometry = Geometry::new(level, members, stripe_blocks).expect("valid geometry");
        let member_blocks = 64 + rng.next_u64() % 4096;
        let capacity = geometry.usable_blocks(member_blocks).expect("capacity");
        let (lba, count) = if iteration % 7 == 0 {
            let count = 0;
            (rng.next_u64() % (capacity + 1), count)
        } else {
            let count = 1 + rng.next_u64() % capacity;
            (rng.next_u64() % (capacity - count + 1), count)
        };
        let access = if rng.next_u64() & 1 == 0 {
            AccessKind::Read
        } else {
            AccessKind::Write
        };
        let plan = geometry
            .plan_range_checked(lba, count, access, member_blocks)
            .expect("valid range");
        cases += 1;
        if count == 0 {
            assert!(plan.extents.is_empty());
            continue;
        }
        assert!(!plan.extents.is_empty());
        for extent in &plan.extents {
            assert!(extent.block_count > 0);
            assert!(extent.member < members);
            assert!(
                extent
                    .start_block
                    .checked_add(extent.block_count)
                    .is_some_and(|end| end <= member_blocks)
            );
            if access == AccessKind::Read {
                assert_eq!(extent.role, RangeRole::Data);
            }
            let (start_byte, length_bytes) = extent.byte_range().expect("plan extent fits bytes");
            assert_eq!(start_byte, extent.start_block * BLOCK_SIZE as u64);
            assert_eq!(length_bytes, extent.block_count * BLOCK_SIZE as u64);
        }
    }
    // Arbitrary bytes must also be safe to pass into geometry/plan entry points.
    for _ in 0..4000 {
        let members = (rng.next_u64() % 10) as u16;
        let stripe_blocks = (rng.next_u64() % 9) as u32;
        let lba = rng.next_u64() % 100_000;
        let count = rng.next_u64() % 8192;
        let member_blocks = 64 + rng.next_u64() % 65_536;
        let access = if rng.next_u64() & 1 == 0 {
            AccessKind::Read
        } else {
            AccessKind::Write
        };
        let level = RaidLevel::from_code((rng.next_u64() % 9) as u8);
        if let Some(level) = level
            && let Ok(geometry) = Geometry::new(level, members, stripe_blocks)
        {
            let _ = geometry.plan_range_checked(lba, count, access, member_blocks);
            let _ = geometry.plan_range(lba, count, access);
        }
    }
    assert_eq!(cases, 4000);
}
