//! Deterministic property tests over the parity, mirror, and plan layers.
//!
//! These use a fixed pseudo-random stream so failures reproduce exactly. The
//! independent conformance oracle remains the source of cross-checking vectors;
//! these properties exercise broad combinations of geometry, alignment, block
//! length, and erasure pattern.

use openraid_core::{
    AccessKind, Geometry, MemberRange, MemberRole, RaidLevel, RangeRole, parity_p, parity_q,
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

    fn below(&mut self, upper: u64) -> u64 {
        self.next_u64() % upper
    }
}

fn random_block(rng: &mut Rng, width: usize) -> Vec<u8> {
    (0..width).map(|_| rng.next_u64() as u8).collect()
}

fn parity_levels() -> [(RaidLevel, &'static [u16], u8); 4] {
    [
        (RaidLevel::Raid4, &[3, 4], 1),
        (RaidLevel::Raid5, &[3, 5], 1),
        (RaidLevel::Raid6, &[4, 5], 2),
        (RaidLevel::Raid6Plus, &[4, 6], 2),
    ]
}

// Test helper: each argument describes one independent erasure-scenario input.
#[allow(clippy::too_many_arguments)]
fn check_recovery(
    geometry: &Geometry,
    data: &[Vec<u8>],
    p: &[u8],
    q: Option<&[u8]>,
    missing_data: &[usize],
    p_present: bool,
    q_present: bool,
    context: &str,
) {
    let present: Vec<Option<&[u8]>> = data
        .iter()
        .enumerate()
        .map(|(slot, block)| {
            if missing_data.contains(&slot) {
                None
            } else {
                Some(block.as_slice())
            }
        })
        .collect();
    let p_argument = if p_present { Some(p) } else { None };
    let q_argument = if q_present { q } else { None };
    let recovered = geometry
        .recover_parity_stripe(&present, p_argument, q_argument)
        .unwrap_or_else(|error| panic!("{context}: recovery failed: {error:?}"));
    assert_eq!(recovered.data, data, "{context}: data");
    assert_eq!(recovered.p, p, "{context}: P");
    assert_eq!(recovered.q.as_deref(), q, "{context}: Q");
}

#[test]
#[cfg_attr(miri, ignore = "bulk property sweep is covered by the normal test job")]
fn parity_generation_and_recovery_round_trip_over_varied_lengths() {
    let mut rng = Rng(0x0A11_CE5E_ED01_2345);
    let widths = [0usize, 1, 2, 7, 31, 64, 255];
    let mut cases = 0usize;
    for (level, member_counts, parity_count) in parity_levels() {
        for &members in member_counts {
            for stripe_blocks in [1u32, 2, 4] {
                let geometry =
                    Geometry::new(level, members, stripe_blocks).expect("valid geometry");
                let data_members = usize::from(geometry.data_members());
                for iteration in 0..6 {
                    let width = widths[(iteration + usize::from(members)) % widths.len()];
                    let data: Vec<Vec<u8>> = (0..data_members)
                        .map(|_| random_block(&mut rng, width))
                        .collect();
                    let references: Vec<&[u8]> =
                        data.iter().map(|block| block.as_slice()).collect();
                    let mut p = vec![0u8; width];
                    parity_p(&references, &mut p).expect("P parity");
                    let q = if parity_count == 2 {
                        let mut value = vec![0u8; width];
                        parity_q(&references, &mut value).expect("Q parity");
                        Some(value)
                    } else {
                        None
                    };
                    let q_ref = q.as_deref();
                    let context = format!("{level:?} n={members} s={stripe_blocks} w={width}");

                    check_recovery(
                        &geometry,
                        &data,
                        &p,
                        q_ref,
                        &[],
                        true,
                        q.is_some(),
                        &context,
                    );

                    for slot in 0..data_members {
                        check_recovery(
                            &geometry,
                            &data,
                            &p,
                            q_ref,
                            &[slot],
                            true,
                            q.is_some(),
                            &format!("{context} missing data {slot} with P"),
                        );
                        if parity_count == 2 {
                            check_recovery(
                                &geometry,
                                &data,
                                &p,
                                q_ref,
                                &[slot],
                                true,
                                false,
                                &format!("{context} missing data {slot} without Q"),
                            );
                            check_recovery(
                                &geometry,
                                &data,
                                &p,
                                q_ref,
                                &[slot],
                                false,
                                true,
                                &format!("{context} missing data {slot} without P"),
                            );
                        }
                    }
                    // Missing parity alone.
                    if parity_count == 1 {
                        check_recovery(
                            &geometry,
                            &data,
                            &p,
                            None,
                            &[],
                            false,
                            false,
                            &format!("{context} P missing"),
                        );
                    } else {
                        check_recovery(
                            &geometry,
                            &data,
                            &p,
                            q_ref,
                            &[],
                            true,
                            false,
                            &format!("{context} Q missing"),
                        );
                        check_recovery(
                            &geometry,
                            &data,
                            &p,
                            q_ref,
                            &[],
                            false,
                            true,
                            &format!("{context} P missing"),
                        );
                        check_recovery(
                            &geometry,
                            &data,
                            &p,
                            q_ref,
                            &[],
                            false,
                            false,
                            &format!("{context} both parity missing"),
                        );
                        for first in 0..data_members {
                            for second in (first + 1)..data_members {
                                check_recovery(
                                    &geometry,
                                    &data,
                                    &p,
                                    q_ref,
                                    &[first, second],
                                    true,
                                    true,
                                    &format!("{context} missing data {first},{second}"),
                                );
                                check_recovery(
                                    &geometry,
                                    &data,
                                    &p,
                                    q_ref,
                                    &[first],
                                    false,
                                    true,
                                    &format!("{context} missing data {first} and P"),
                                );
                                check_recovery(
                                    &geometry,
                                    &data,
                                    &p,
                                    q_ref,
                                    &[first],
                                    true,
                                    false,
                                    &format!("{context} missing data {first} and Q"),
                                );
                            }
                        }
                    }
                    cases += 1;
                }
            }
        }
    }
    assert!(cases >= 50, "expected broad coverage, ran {cases}");
}

#[test]
fn mirror_recovery_returns_the_first_surviving_copy() {
    let mut rng = Rng(0x005E_ED0F_1122_3344);
    let widths = [0usize, 1, 17, 64];
    let mut cases = 0usize;
    let mirror_levels = [
        (RaidLevel::Raid1, &[2u16, 3, 4][..]),
        (RaidLevel::Raid10, &[4u16, 6][..]),
    ];
    for (level, member_counts) in mirror_levels {
        for &members in member_counts {
            let geometry = Geometry::new(level, members, 2).expect("valid geometry");
            for &width in &widths {
                let data = random_block(&mut rng, width);
                let count = usize::from(geometry.copies_per_data_block());
                let expected_copies = if level == RaidLevel::Raid1 {
                    usize::from(members)
                } else {
                    2
                };
                assert_eq!(count, expected_copies);
                let patterns = 1usize << count;
                for mask in 0..patterns {
                    let copies: Vec<Option<&[u8]>> = (0..count)
                        .map(|index| {
                            if mask & (1 << index) == 0 {
                                Some(data.as_slice())
                            } else {
                                None
                            }
                        })
                        .collect();
                    let result = geometry.recover_mirror_block(&copies);
                    if mask == patterns - 1 {
                        assert_eq!(result, Err(openraid_core::CodeError::TooManyErasures));
                    } else {
                        assert_eq!(
                            result,
                            Ok(data.clone()),
                            "{level:?} n={members} w={width} mask={mask}"
                        );
                    }
                    cases += 1;
                }
            }
        }
    }
    assert!(cases >= 100, "expected broad coverage, ran {cases}");
}

#[test]
fn mapping_matches_stripe_arithmetic_for_random_lbas() {
    let mut rng = Rng(0x0A11_0B1E_2200_3344);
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
    let mut cases = 0usize;
    for (level, member_counts) in shapes {
        for &members in member_counts {
            for stripe_blocks in [1u32, 2, 4] {
                let geometry =
                    Geometry::new(level, members, stripe_blocks).expect("valid geometry");
                let member_blocks = 64 + rng.below(4096);
                let capacity = geometry.usable_blocks(member_blocks).expect("capacity");
                let payload = geometry.payload_blocks_per_stripe();
                let stripe_blocks = u64::from(stripe_blocks);
                for _ in 0..25 {
                    let lba = rng.below(capacity);
                    let mapping = geometry.map_lba(lba).expect("mapping");
                    assert_eq!(mapping.stripe, lba / payload);
                    assert_eq!(mapping.data_slot, ((lba % payload) / stripe_blocks) as u16);
                    assert_eq!(
                        mapping.block_in_stripe,
                        ((lba % payload) % stripe_blocks) as u32
                    );
                    assert_eq!(
                        geometry.member_block(&mapping).expect("member block"),
                        mapping.stripe * stripe_blocks + u64::from(mapping.block_in_stripe)
                    );

                    let mut copies = [0u16; 255];
                    let count = geometry
                        .data_copies(mapping.stripe, mapping.data_slot, &mut copies)
                        .expect("copies");
                    assert_eq!(count as u16, geometry.copies_per_data_block());
                    for &member in &copies[..count] {
                        assert!(member < geometry.members());
                        assert_eq!(
                            geometry.member_role(mapping.stripe, member).expect("role"),
                            MemberRole::Data(mapping.data_slot)
                        );
                    }
                    let placement = geometry.parity_placement(mapping.stripe);
                    if let Some(member) = placement.p {
                        assert_eq!(
                            geometry
                                .member_role(mapping.stripe, member)
                                .expect("P role"),
                            MemberRole::ParityP
                        );
                    }
                    if let Some(member) = placement.q {
                        assert_eq!(
                            geometry
                                .member_role(mapping.stripe, member)
                                .expect("Q role"),
                            MemberRole::ParityQ
                        );
                    }
                    cases += 1;
                }
            }
        }
    }
    assert!(cases >= 500, "expected broad mapping coverage, ran {cases}");
}

fn data_extent_totals(
    geometry: &Geometry,
    stripe: u64,
    extents: &[MemberRange],
) -> Vec<(u16, u64)> {
    let mut totals: Vec<(u16, u64)> = Vec::new();
    for extent in extents {
        if extent.role != RangeRole::Data {
            continue;
        }
        let MemberRole::Data(slot) = geometry
            .member_role(stripe, extent.member)
            .expect("member role")
        else {
            panic!("data extent on a parity member");
        };
        match totals.iter_mut().find(|(existing, _)| *existing == slot) {
            Some((_, total)) => *total += extent.block_count,
            None => totals.push((slot, extent.block_count)),
        }
    }
    let copies = u64::from(geometry.copies_per_data_block());
    for (_, total) in &mut totals {
        assert_eq!(*total % copies, 0, "copies should be equal");
        *total /= copies;
    }
    totals
}

#[test]
#[cfg_attr(miri, ignore = "bulk property sweep is covered by the normal test job")]
fn write_plans_cover_unaligned_and_multi_stripe_ranges() {
    let mut rng = Rng(0xC0FF_EE00_1234_5678);
    let cases = [
        (RaidLevel::Raid5, 3u16),
        (RaidLevel::Raid6, 4),
        (RaidLevel::Raid6Plus, 5),
        (RaidLevel::Raid10, 6),
        (RaidLevel::Raid1, 3),
    ];
    let mut checked = 0usize;
    for (level, members) in cases {
        let geometry = Geometry::new(level, members, 4).expect("valid geometry");
        let payload = geometry.payload_blocks_per_stripe();
        let member_blocks = 80u64;
        let capacity = geometry.usable_blocks(member_blocks).expect("capacity");
        for iteration in 0..40 {
            let count = 1 + rng.below(payload * 3 + 5);
            let lba = rng.below(capacity - count + 1);
            let plan = geometry
                .plan_range_checked(lba, count, AccessKind::Write, member_blocks)
                .expect("valid write plan");
            let first_stripe = lba / payload;
            let last_stripe = (lba + count - 1) / payload;
            let touched_stripes = last_stripe - first_stripe + 1;
            if touched_stripes > 1 {
                checked += 1;
            }
            let parity_extents = plan
                .extents
                .iter()
                .filter(|extent| extent.role != RangeRole::Data)
                .count();
            assert_eq!(
                parity_extents,
                touched_stripes as usize * usize::from(geometry.parity_members()),
                "{level:?} iteration {iteration}: parity extents"
            );
            for stripe in first_stripe..=last_stripe {
                let stripe_extents: Vec<MemberRange> = plan
                    .extents
                    .iter()
                    .copied()
                    .filter(|extent| extent.start_block / 4 == stripe)
                    .collect();
                let totals = data_extent_totals(&geometry, stripe, &stripe_extents);
                let stripe_base = stripe * payload;
                let local_start = lba.max(stripe_base);
                let local_end = (lba + count).min(stripe_base + payload);
                for slot in 0..geometry.data_members() {
                    let slot_start = stripe_base + u64::from(slot) * 4;
                    let expected = local_end
                        .min(slot_start + 4)
                        .saturating_sub(local_start.max(slot_start));
                    let actual = totals
                        .iter()
                        .find(|(existing, _)| *existing == slot)
                        .map(|(_, total)| *total)
                        .unwrap_or(0);
                    assert_eq!(
                        actual, expected,
                        "{level:?} iteration {iteration}: slot {slot}"
                    );
                }
            }
        }
    }
    assert!(checked >= 10, "expected multi-stripe plans, saw {checked}");
}
