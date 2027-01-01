#![no_main]

use libfuzzer_sys::fuzz_target;
use openraid_core::{AccessKind, Geometry, RaidLevel, RangeRole};

// Structured control inputs: geometry selection and a logical range plan.
// Arbitrary bytes must never panic, and every accepted plan must stay within
// the member layout.
fuzz_target!(|data: &[u8]| {
    if data.len() < 32 {
        return;
    }
    let members = u16::from_le_bytes([data[0], data[1]]);
    let stripe_blocks = u32::from_le_bytes([data[2], data[3], data[4], data[5]]);
    let lba = u64::from_le_bytes(data[6..14].try_into().expect("slice"));
    let count = u64::from_le_bytes(data[14..22].try_into().expect("slice"));
    let member_blocks = u64::from_le_bytes(data[22..30].try_into().expect("slice"));
    // Keep generated plans small enough to inspect exhaustively; a production
    // caller is expected to plan bounded I/O ranges rather than whole arrays.
    if lba > 1_000_000 || count > 8192 || member_blocks > 1_000_000 {
        return;
    }
    let access = if data[30] & 1 == 0 {
        AccessKind::Read
    } else {
        AccessKind::Write
    };
    let Some(level) = RaidLevel::from_code(data[31]) else {
        return;
    };
    let Ok(geometry) = Geometry::new(level, members, stripe_blocks) else {
        return;
    };
    let Ok(plan) = geometry.plan_range_checked(lba, count, access, member_blocks) else {
        return;
    };

    if count == 0 {
        assert!(plan.extents.is_empty());
        return;
    }
    assert!(!plan.extents.is_empty());
    let capacity = geometry.usable_blocks(member_blocks).expect("capacity");
    assert!(lba.checked_add(count).is_some_and(|end| end <= capacity));

    let mut parity_extents = 0usize;
    for extent in &plan.extents {
        assert!(extent.block_count > 0);
        assert!(
            extent.start_block.checked_add(extent.block_count).is_some()
        );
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
        if extent.role != RangeRole::Data {
            parity_extents += 1;
        }
    }
    if access == AccessKind::Read {
        assert_eq!(parity_extents, 0);
    }
});
