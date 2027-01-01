// The scrub cases exercise multi-kilobyte stripe units across many stripes.
#![cfg(not(miri))]

use openraid_core::{
    BLOCK_SIZE, DataAreaReader, Geometry, ParityKind, RaidLevel, ScrubError, ScrubIssue,
    UnverifiedReason, parity_p, parity_q, scrub_volume,
};

struct MemoryArray {
    stripe_bytes: usize,
    data: Vec<Vec<u8>>,
    failed_members: Vec<bool>,
}

impl MemoryArray {
    fn new(geometry: Geometry, stripes: u64) -> Self {
        let stripe_bytes = usize::try_from(geometry.stripe_bytes()).expect("stripe bytes");
        let members = usize::from(geometry.members());
        Self {
            stripe_bytes,
            data: vec![vec![0u8; stripes as usize * stripe_bytes]; members],
            failed_members: vec![false; members],
        }
    }

    fn write_unit(&mut self, member: u16, stripe: u64, bytes: &[u8]) {
        let start = stripe as usize * self.stripe_bytes;
        self.data[usize::from(member)][start..start + self.stripe_bytes].copy_from_slice(bytes);
    }

    fn corrupt(&mut self, member: u16, stripe: u64, offset: usize) {
        let index = stripe as usize * self.stripe_bytes + offset;
        self.data[usize::from(member)][index] ^= 0x5A;
    }
}

impl DataAreaReader for MemoryArray {
    type Error = ();

    fn read_blocks(
        &mut self,
        member: u16,
        start_block: u64,
        out: &mut [u8],
    ) -> Result<(), Self::Error> {
        if self.failed_members.get(usize::from(member)).copied() != Some(false) {
            return Err(());
        }
        let start = usize::try_from(start_block).map_err(|_| ())? * BLOCK_SIZE;
        let end = start.checked_add(out.len()).ok_or(())?;
        let source = self
            .data
            .get(usize::from(member))
            .and_then(|data| data.get(start..end))
            .ok_or(())?;
        out.copy_from_slice(source);
        Ok(())
    }
}

fn build_array(geometry: Geometry, stripes: u64, seed: u8) -> MemoryArray {
    let stripe_bytes = usize::try_from(geometry.stripe_bytes()).expect("stripe bytes");
    let mut array = MemoryArray::new(geometry, stripes);
    for stripe in 0..stripes {
        let mut data: Vec<Vec<u8>> = Vec::new();
        for slot in 0..geometry.data_members() {
            let unit: Vec<u8> = (0..stripe_bytes)
                .map(|index| {
                    ((usize::from(slot) * 53
                        + index * 17
                        + stripe as usize * 7
                        + usize::from(seed))
                        & 0xFF) as u8
                })
                .collect();
            let mut copies = [0u16; 255];
            let count = geometry
                .data_copies(stripe, slot, &mut copies)
                .expect("copies");
            for &member in &copies[..count] {
                array.write_unit(member, stripe, &unit);
            }
            data.push(unit);
        }
        if geometry.parity_members() > 0 {
            let refs: Vec<&[u8]> = data.iter().map(|unit| unit.as_slice()).collect();
            let mut p = vec![0u8; stripe_bytes];
            parity_p(&refs, &mut p).expect("P");
            let q = if geometry.parity_members() == 2 {
                let mut q = vec![0u8; stripe_bytes];
                parity_q(&refs, &mut q).expect("Q");
                Some(q)
            } else {
                None
            };
            let placement = geometry.parity_placement(stripe);
            if let Some(member) = placement.p {
                array.write_unit(member, stripe, &p);
            }
            if let (Some(member), Some(q)) = (placement.q, q.as_deref()) {
                array.write_unit(member, stripe, q);
            }
        }
    }
    array
}

fn data_blocks(geometry: Geometry, stripes: u64) -> u64 {
    stripes * u64::from(geometry.stripe_blocks())
}

#[test]
fn clean_parity_arrays_scrub_without_issues() {
    let cases = [
        (RaidLevel::Raid4, 4, 2),
        (RaidLevel::Raid5, 4, 2),
        (RaidLevel::Raid6, 5, 2),
        (RaidLevel::Raid6Plus, 6, 2),
    ];
    for (level, members, stripe_blocks) in cases {
        let geometry = Geometry::new(level, members, stripe_blocks).expect("geometry");
        let stripes = 3;
        let mut array = build_array(geometry, stripes, 9);
        let report =
            scrub_volume(&geometry, data_blocks(geometry, stripes), &mut array).expect("scrub");
        assert!(report.is_clean(), "{level:?}: {:?}", report.issues);
        assert!(!report.has_mismatch());
        assert!(!report.is_incomplete());
        assert_eq!(report.stripes_scanned, stripes);
        assert_eq!(report.clean_stripes, stripes);
        assert_eq!(report.mismatched_stripes, 0);
        assert_eq!(report.incomplete_stripes, 0);
        assert!(report.issues.is_empty());
    }
}

#[test]
fn clean_mirror_and_unredundant_arrays_scrub_without_issues() {
    let cases = [
        (RaidLevel::NonRaid, 1, 2),
        (RaidLevel::Raid0, 4, 2),
        (RaidLevel::Raid1, 4, 2),
        (RaidLevel::Raid10, 6, 2),
    ];
    for (level, members, stripe_blocks) in cases {
        let geometry = Geometry::new(level, members, stripe_blocks).expect("geometry");
        let stripes = 3;
        let mut array = build_array(geometry, stripes, 4);
        let report =
            scrub_volume(&geometry, data_blocks(geometry, stripes), &mut array).expect("scrub");
        assert!(report.is_clean(), "{level:?}: {:?}", report.issues);
        assert_eq!(report.clean_stripes, stripes);
        assert_eq!(report.stripes_scanned, stripes);
    }
}

#[test]
fn parity_mismatch_is_reported_without_repair_or_guessing() {
    let geometry = Geometry::new(RaidLevel::Raid5, 4, 2).expect("geometry");
    let stripes = 3;
    let mut array = build_array(geometry, stripes, 1);
    // Corrupt one data byte in stripe 1. Stored P still reflects the original.
    let corrupted_member = geometry
        .primary_member(1, 0)
        .expect("primary member for stripe 1 slot 0");
    array.corrupt(corrupted_member, 1, 17);
    let before = array.data.clone();
    let report =
        scrub_volume(&geometry, data_blocks(geometry, stripes), &mut array).expect("scrub");
    assert!(!report.is_clean());
    assert!(report.has_mismatch());
    assert_eq!(report.mismatched_stripes, 1);
    assert_eq!(report.clean_stripes, 2);
    assert_eq!(
        report.issues,
        vec![ScrubIssue::ParityMismatch {
            stripe: 1,
            parity: ParityKind::P,
            member: 1,
        }]
    );
    // The scrub is read-only: it reports evidence and never picks a winner.
    assert_eq!(array.data, before);
}

#[test]
fn raid6_reports_p_and_q_mismatches_separately() {
    let geometry = Geometry::new(RaidLevel::Raid6, 5, 2).expect("geometry");
    let stripes = 2;
    let mut array = build_array(geometry, stripes, 3);
    // Corrupt data in stripe 0: both P and Q no longer match.
    let data_member = geometry.primary_member(0, 1).expect("member");
    array.corrupt(data_member, 0, 5);
    let report =
        scrub_volume(&geometry, data_blocks(geometry, stripes), &mut array).expect("scrub");
    let placement = geometry.parity_placement(0);
    assert_eq!(
        report.issues,
        vec![
            ScrubIssue::ParityMismatch {
                stripe: 0,
                parity: ParityKind::P,
                member: placement.p.expect("P"),
            },
            ScrubIssue::ParityMismatch {
                stripe: 0,
                parity: ParityKind::Q,
                member: placement.q.expect("Q"),
            },
        ]
    );
    assert_eq!(report.mismatched_stripes, 1);
    assert_eq!(report.clean_stripes, 1);

    // Corrupt only Q in stripe 1: only Q is reported.
    let mut array = build_array(geometry, stripes, 3);
    let placement = geometry.parity_placement(1);
    array.corrupt(placement.q.expect("Q"), 1, 9);
    let report =
        scrub_volume(&geometry, data_blocks(geometry, stripes), &mut array).expect("scrub");
    assert_eq!(
        report.issues,
        vec![ScrubIssue::ParityMismatch {
            stripe: 1,
            parity: ParityKind::Q,
            member: placement.q.expect("Q"),
        }]
    );
}

#[test]
fn corruption_of_stored_parity_is_detected() {
    let geometry = Geometry::new(RaidLevel::Raid4, 4, 1).expect("geometry");
    let stripes = 2;
    let mut array = build_array(geometry, stripes, 6);
    array.corrupt(3, 1, 0);
    let report =
        scrub_volume(&geometry, data_blocks(geometry, stripes), &mut array).expect("scrub");
    assert_eq!(
        report.issues,
        vec![ScrubIssue::ParityMismatch {
            stripe: 1,
            parity: ParityKind::P,
            member: 3,
        }]
    );
}

#[test]
fn mirror_mismatch_lists_all_present_copies() {
    let geometry = Geometry::new(RaidLevel::Raid1, 3, 2).expect("geometry");
    let stripes = 2;
    let mut array = build_array(geometry, stripes, 2);
    array.corrupt(1, 0, 3);
    let before = array.data.clone();
    let report =
        scrub_volume(&geometry, data_blocks(geometry, stripes), &mut array).expect("scrub");
    assert!(!report.is_clean());
    assert!(report.has_mismatch());
    assert_eq!(report.mismatched_stripes, 1);
    assert_eq!(report.clean_stripes, 1);
    assert_eq!(
        report.issues,
        vec![ScrubIssue::MirrorMismatch {
            stripe: 0,
            data_slot: 0,
            present_members: vec![0, 1, 2],
        }]
    );
    assert_eq!(array.data, before);
}

#[test]
fn raid10_reports_only_the_affected_slot() {
    let geometry = Geometry::new(RaidLevel::Raid10, 6, 2).expect("geometry");
    let stripes = 2;
    let mut array = build_array(geometry, stripes, 8);
    // Data slot 1 lives on members 1 and 4; corrupt only member 4.
    array.corrupt(4, 1, 11);
    let report =
        scrub_volume(&geometry, data_blocks(geometry, stripes), &mut array).expect("scrub");
    assert_eq!(
        report.issues,
        vec![ScrubIssue::MirrorMismatch {
            stripe: 1,
            data_slot: 1,
            present_members: vec![1, 4],
        }]
    );
    assert_eq!(report.mismatched_stripes, 1);
    assert_eq!(report.clean_stripes, 1);
}

#[test]
fn read_failures_are_incomplete_not_mismatches() {
    let geometry = Geometry::new(RaidLevel::Raid4, 4, 2).expect("geometry");
    let stripes = 3;
    let mut array = build_array(geometry, stripes, 5);
    array.failed_members[0] = true;
    let report =
        scrub_volume(&geometry, data_blocks(geometry, stripes), &mut array).expect("scrub");
    assert!(!report.has_mismatch());
    assert!(report.is_incomplete());
    assert_eq!(report.mismatched_stripes, 0);
    assert_eq!(report.incomplete_stripes, 3);
    assert_eq!(report.clean_stripes, 0);
    let read_failures = report
        .issues
        .iter()
        .filter(|issue| matches!(issue, ScrubIssue::ReadFailed { member: 0, .. }))
        .count();
    assert_eq!(read_failures, 3);
    let unverified = report
        .issues
        .iter()
        .filter(|issue| {
            matches!(
                issue,
                ScrubIssue::Unverified {
                    reason: UnverifiedReason::MissingData,
                    ..
                }
            )
        })
        .count();
    assert_eq!(unverified, 3);
}

#[test]
fn missing_parity_is_reported_as_unverified() {
    let geometry = Geometry::new(RaidLevel::Raid4, 4, 2).expect("geometry");
    let stripes = 2;
    let mut array = build_array(geometry, stripes, 7);
    array.failed_members[3] = true; // RAID 4 parity is always member 3.
    let report =
        scrub_volume(&geometry, data_blocks(geometry, stripes), &mut array).expect("scrub");
    assert!(!report.has_mismatch());
    assert!(report.is_incomplete());
    assert_eq!(report.incomplete_stripes, 2);
    assert_eq!(
        report
            .issues
            .iter()
            .filter(|issue| matches!(
                issue,
                ScrubIssue::Unverified {
                    reason: UnverifiedReason::MissingParity,
                    ..
                }
            ))
            .count(),
        2
    );
}

#[test]
fn raid10_with_one_missing_copy_is_unverified() {
    let geometry = Geometry::new(RaidLevel::Raid10, 4, 2).expect("geometry");
    let stripes = 2;
    let mut array = build_array(geometry, stripes, 6);
    array.failed_members[3] = true;
    let report =
        scrub_volume(&geometry, data_blocks(geometry, stripes), &mut array).expect("scrub");
    assert!(!report.has_mismatch());
    assert!(report.is_incomplete());
    assert_eq!(report.incomplete_stripes, 2);
    let missing_copy = report
        .issues
        .iter()
        .filter(|issue| {
            matches!(
                issue,
                ScrubIssue::Unverified {
                    reason: UnverifiedReason::MissingCopy,
                    ..
                }
            )
        })
        .count();
    assert_eq!(missing_copy, 2);
}

#[test]
fn unredundant_levels_only_report_read_failures() {
    for level in [RaidLevel::NonRaid, RaidLevel::Raid0] {
        let members = if level == RaidLevel::NonRaid { 1 } else { 3 };
        let geometry = Geometry::new(level, members, 2).expect("geometry");
        let stripes = 2;
        let mut array = build_array(geometry, stripes, 1);
        array.failed_members[0] = true;
        let report =
            scrub_volume(&geometry, data_blocks(geometry, stripes), &mut array).expect("scrub");
        assert!(!report.has_mismatch());
        assert!(report.is_incomplete());
        assert!(
            report
                .issues
                .iter()
                .all(|issue| matches!(issue, ScrubIssue::ReadFailed { .. }))
        );
    }
}

#[test]
fn trailing_incomplete_stripe_units_are_not_scrubbed() {
    let geometry = Geometry::new(RaidLevel::Raid5, 4, 2).expect("geometry");
    let stripes = 2;
    let mut array = build_array(geometry, stripes, 4);
    let report = scrub_volume(
        &geometry,
        data_blocks(geometry, stripes) + u64::from(geometry.stripe_blocks()) - 1,
        &mut array,
    )
    .expect("scrub");
    assert!(report.is_clean());
    assert_eq!(report.stripes_scanned, stripes);
}

#[test]
fn scrub_rejects_capacity_without_a_complete_stripe() {
    let geometry = Geometry::new(RaidLevel::Raid5, 4, 2).expect("geometry");
    let mut array = MemoryArray::new(geometry, 1);
    assert_eq!(
        scrub_volume(&geometry, 1, &mut array),
        Err(ScrubError::NoCompleteStripe)
    );
}
