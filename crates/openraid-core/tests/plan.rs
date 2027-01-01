use std::fs;
use std::path::PathBuf;

use openraid_core::{
    AccessKind, BLOCK_SIZE, Geometry, GeometryError, MemberRange, RaidLevel, RangePlan, RangeRole,
};
use serde_json::Value;

fn load_vectors(name: &str) -> Vec<Value> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("vectors")
        .join(name);
    let text = fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()));
    serde_json::from_str(&text)
        .unwrap_or_else(|error| panic!("failed to parse {}: {error}", path.display()))
}

fn geometry(vector: &Value) -> Geometry {
    let level = vector["level"].as_str().expect("level string");
    let level = RaidLevel::from_name(level).unwrap_or_else(|| panic!("unknown level {level}"));
    Geometry::new(
        level,
        vector["members"].as_u64().expect("members") as u16,
        vector["stripe_blocks"].as_u64().expect("stripe_blocks") as u32,
    )
    .expect("valid vector geometry")
}

fn access(vector: &Value) -> AccessKind {
    match vector["access"].as_str().expect("access string") {
        "read" => AccessKind::Read,
        "write" => AccessKind::Write,
        other => panic!("unknown access {other}"),
    }
}

fn role(text: &str) -> RangeRole {
    match text {
        "Data" => RangeRole::Data,
        "ParityP" => RangeRole::ParityP,
        "ParityQ" => RangeRole::ParityQ,
        other => panic!("unknown role {other}"),
    }
}

#[test]
#[cfg_attr(miri, ignore = "bulk vector sweep is covered by the normal test job")]
fn plan_vectors_match_oracle() {
    for vector in load_vectors("plan_vectors.json") {
        let name = vector["name"].as_str().unwrap_or("<unnamed>");
        let geometry = geometry(&vector);
        let lba = vector["lba"].as_u64().expect("lba");
        let block_count = vector["block_count"].as_u64().expect("block_count");
        let access = access(&vector);
        let member_blocks = vector["member_blocks"].as_u64().expect("member_blocks");
        let capacity = vector["capacity"].as_u64().expect("capacity");
        assert_eq!(
            geometry.usable_blocks(member_blocks).expect("capacity"),
            capacity,
            "{name}: capacity"
        );

        let expected_extents: Vec<MemberRange> = vector["extents"]
            .as_array()
            .expect("extents array")
            .iter()
            .map(|extent| MemberRange {
                member: extent["member"].as_u64().expect("member") as u16,
                start_block: extent["start_block"].as_u64().expect("start_block"),
                block_count: extent["block_count"].as_u64().expect("block_count"),
                role: role(extent["role"].as_str().expect("role string")),
            })
            .collect();
        let expected = RangePlan {
            lba,
            block_count,
            access,
            extents: expected_extents,
        };

        let plan = geometry
            .plan_range(lba, block_count, access)
            .unwrap_or_else(|error| panic!("{name}: plan failed: {error:?}"));
        assert_eq!(plan, expected, "{name}: plan");
        assert_eq!(
            geometry
                .plan_range_checked(lba, block_count, access, member_blocks)
                .unwrap_or_else(|error| panic!("{name}: checked plan failed: {error:?}")),
            expected,
            "{name}: checked plan"
        );

        assert_eq!(
            plan.byte_range(),
            Some((
                lba.checked_mul(BLOCK_SIZE as u64).expect("lba bytes"),
                block_count
                    .checked_mul(BLOCK_SIZE as u64)
                    .expect("count bytes"),
            )),
            "{name}: logical byte range"
        );
        for extent in &plan.extents {
            assert!(extent.block_count > 0, "{name}: empty extent");
            assert!(
                extent
                    .start_block
                    .checked_add(extent.block_count)
                    .is_some_and(|end| end <= member_blocks),
                "{name}: extent beyond member capacity"
            );
            assert_eq!(
                extent.byte_range(),
                Some((
                    extent.start_block * BLOCK_SIZE as u64,
                    extent.block_count * BLOCK_SIZE as u64,
                )),
                "{name}: extent byte range"
            );
        }
    }
}

#[test]
#[cfg_attr(miri, ignore = "bulk vector sweep is covered by the normal test job")]
fn plan_error_vectors_are_rejected() {
    for vector in load_vectors("plan_error_vectors.json") {
        let name = vector["name"].as_str().unwrap_or("<unnamed>");
        let geometry = geometry(&vector);
        let lba = vector["lba"].as_u64().expect("lba");
        let block_count = vector["block_count"].as_u64().expect("block_count");
        let access = access(&vector);
        let member_blocks = vector["member_blocks"].as_u64().expect("member_blocks");
        let expected = match vector["expected_error"].as_str().expect("expected_error") {
            "RangeOutOfCapacity" => GeometryError::RangeOutOfCapacity,
            "ArithmeticOverflow" => GeometryError::ArithmeticOverflow,
            other => panic!("{name}: unknown expected error {other}"),
        };
        assert_eq!(
            geometry.plan_range_checked(lba, block_count, access, member_blocks),
            Err(expected),
            "{name}"
        );
    }
}

#[test]
fn zero_length_plans_are_empty_even_at_capacity() {
    let geometry = Geometry::new(RaidLevel::Raid5, 4, 2).expect("geometry");
    let capacity = geometry.usable_blocks(17).expect("capacity");
    for access in [AccessKind::Read, AccessKind::Write] {
        let plan = geometry
            .plan_range_checked(capacity, 0, access, 17)
            .expect("zero-length plan at capacity is valid");
        assert_eq!(plan.lba, capacity);
        assert_eq!(plan.block_count, 0);
        assert_eq!(plan.access, access);
        assert!(plan.extents.is_empty());
        assert_eq!(plan.byte_range(), Some((capacity * BLOCK_SIZE as u64, 0)));
    }
}

#[test]
fn reads_never_include_parity_but_writes_include_full_parity_units() {
    let geometry = Geometry::new(RaidLevel::Raid6, 5, 2).expect("geometry");
    let read = geometry
        .plan_range(1, 7, AccessKind::Read)
        .expect("read plan");
    assert!(
        read.extents
            .iter()
            .all(|extent| extent.role == RangeRole::Data)
    );
    let write = geometry
        .plan_range(1, 7, AccessKind::Write)
        .expect("write plan");
    let p_extents: Vec<&MemberRange> = write
        .extents
        .iter()
        .filter(|extent| extent.role == RangeRole::ParityP)
        .collect();
    let q_extents: Vec<&MemberRange> = write
        .extents
        .iter()
        .filter(|extent| extent.role == RangeRole::ParityQ)
        .collect();
    assert_eq!(p_extents.len(), 2, "two touched stripes");
    assert_eq!(q_extents.len(), 2, "two touched stripes");
    for extent in p_extents.into_iter().chain(q_extents) {
        assert_eq!(extent.block_count, u64::from(geometry.stripe_blocks()));
    }
}

#[test]
fn mirror_reads_plan_every_copy() {
    let raid10 = Geometry::new(RaidLevel::Raid10, 6, 2).expect("raid10");
    let plan = raid10
        .plan_range(0, 2, AccessKind::Read)
        .expect("raid10 read plan");
    let mut members: Vec<u16> = plan.extents.iter().map(|extent| extent.member).collect();
    members.sort_unstable();
    assert_eq!(members, vec![0, 3]);
    assert!(
        plan.extents
            .iter()
            .all(|extent| extent.role == RangeRole::Data)
    );

    let raid1 = Geometry::new(RaidLevel::Raid1, 4, 1).expect("raid1");
    let plan = raid1
        .plan_range(3, 1, AccessKind::Read)
        .expect("raid1 read plan");
    let mut members: Vec<u16> = plan.extents.iter().map(|extent| extent.member).collect();
    members.sort_unstable();
    assert_eq!(members, vec![0, 1, 2, 3]);
}

#[test]
fn byte_ranges_report_overflow_instead_of_wrapping() {
    let extent = MemberRange {
        member: 0,
        start_block: u64::MAX,
        block_count: 1,
        role: RangeRole::Data,
    };
    assert_eq!(extent.byte_range(), None);
    let plan = RangePlan {
        lba: u64::MAX,
        block_count: 1,
        access: AccessKind::Read,
        extents: Vec::new(),
    };
    assert_eq!(plan.byte_range(), None);
}
