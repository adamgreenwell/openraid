use openraid_core::{
    BLOCK_SIZE, CodeError, Geometry, GeometryError, RaidLevel, gf_inv, gf_mul, gf_pow, parity_p,
    parity_q,
};

#[test]
fn gf256_is_a_field() {
    assert_eq!(gf_mul(0, 0x57), 0);
    assert_eq!(gf_mul(1, 0x57), 0x57);
    assert!(gf_inv(0).is_none());
    for value in 1..=255u16 {
        let value = value as u8;
        let inverse = gf_inv(value).expect("non-zero has inverse");
        assert_eq!(gf_mul(value, inverse), 1, "inverse of {value:#04x}");
        for other in [2u8, 3, 0x53, 0xca, 0xff] {
            assert_eq!(gf_mul(value, other), gf_mul(other, value));
            assert_eq!(
                gf_mul(gf_mul(value, other), 7),
                gf_mul(value, gf_mul(other, 7))
            );
        }
    }
    assert_eq!(gf_pow(2, 255), 1);
    assert_eq!(gf_pow(2, 8), 0x1d);
}

#[test]
fn geometry_validation_rejects_bad_shapes() {
    assert_eq!(
        Geometry::new(RaidLevel::Raid5, 4, 0),
        Err(GeometryError::ZeroStripeBlocks)
    );
    assert_eq!(
        Geometry::new(RaidLevel::Raid5, 4, 3),
        Err(GeometryError::StripeBlocksNotPowerOfTwo)
    );
    assert_eq!(
        Geometry::new(RaidLevel::NonRaid, 2, 8),
        Err(GeometryError::InvalidMemberCount)
    );
    assert_eq!(
        Geometry::new(RaidLevel::Raid6, 3, 8),
        Err(GeometryError::NotEnoughMembers)
    );
    assert_eq!(
        Geometry::new(RaidLevel::Raid10, 5, 8),
        Err(GeometryError::Raid10RequiresEvenMembers)
    );
    assert!(Geometry::new(RaidLevel::Raid6, 6, 16).is_ok());
}

#[test]
fn raid5_rotation_matches_the_specification_example() {
    let geometry = Geometry::new(RaidLevel::Raid5, 4, 2).expect("valid geometry");
    let first = geometry.map_lba(0).expect("mapping");
    assert_eq!(first.stripe, 0);
    assert_eq!(first.data_slot, 0);
    assert_eq!(geometry.primary_member(0, 0).unwrap(), 1);
    assert_eq!(geometry.parity_placement(0).p, Some(0));

    let next_stripe = geometry.map_lba(6).expect("mapping");
    assert_eq!(next_stripe.stripe, 1);
    assert_eq!(next_stripe.data_slot, 0);
    assert_eq!(geometry.primary_member(1, 0).unwrap(), 2);
    assert_eq!(geometry.parity_placement(1).p, Some(1));
}

#[test]
fn raid6_plus_uses_dedicated_parity_members() {
    let geometry = Geometry::new(RaidLevel::Raid6Plus, 4, 8).expect("valid geometry");
    let placement = geometry.parity_placement(123);
    assert_eq!(placement.p, Some(2));
    assert_eq!(placement.q, Some(3));
    for slot in 0..geometry.data_members() {
        let mut copies = [0u16; 2];
        let count = geometry.data_copies(123, slot, &mut copies).unwrap();
        assert_eq!(count, 1);
        assert_eq!(copies[0], slot);
    }
    assert_eq!(
        geometry.member_role(123, 2).unwrap(),
        openraid_core::MemberRole::ParityP
    );
    assert_eq!(
        geometry.member_role(123, 3).unwrap(),
        openraid_core::MemberRole::ParityQ
    );
}

#[test]
fn simple_parity_and_recovery_example() {
    let data = [&[0x01u8, 0x02][..], &[0x04u8, 0x08][..]];
    let mut p = [0u8; 2];
    let mut q = [0u8; 2];
    parity_p(&data, &mut p).unwrap();
    parity_q(&data, &mut q).unwrap();
    assert_eq!(p, [0x05, 0x0a]);
    assert_eq!(q, [0x09, 0x12]);

    let geometry = Geometry::new(RaidLevel::Raid6, 4, 1).expect("valid geometry");
    let recovered = geometry
        .recover_parity_stripe(&[None, Some(data[1])], Some(&p[..]), Some(&q[..]))
        .expect("recover first data block");
    assert_eq!(recovered.data[0], data[0]);
    assert_eq!(recovered.p, p);
    assert_eq!(recovered.q.as_deref(), Some(&q[..]));
}

#[test]
fn capacity_uses_only_complete_stripes() {
    let geometry = Geometry::new(RaidLevel::Raid5, 4, 2).expect("valid geometry");
    assert_eq!(geometry.usable_blocks(13).unwrap(), 36);
    assert_eq!(geometry.usable_blocks(12).unwrap(), 36);
    assert_eq!(geometry.usable_blocks(11).unwrap(), 30);
    assert_eq!(geometry.stripe_bytes(), 2 * BLOCK_SIZE as u64);
}

#[test]
fn q_parity_rejects_more_coefficients_than_the_field_can_provide() {
    let blocks = vec![vec![0u8; 1]; 256];
    let references: Vec<&[u8]> = blocks.iter().map(|block| block.as_slice()).collect();
    let mut output = [0u8; 1];
    assert_eq!(
        parity_q(&references, &mut output),
        Err(CodeError::TooManyDataBlocks)
    );
}
