use openraid_core::{CodeError, Geometry, RaidLevel};

fn geometry(level: RaidLevel, members: u16) -> Geometry {
    Geometry::new(level, members, 1).expect("valid geometry")
}

#[test]
fn raid1_returns_any_surviving_copy() {
    let geometry = geometry(RaidLevel::Raid1, 4);
    let copies = [
        Some(&[1u8, 2, 3][..]),
        Some(&[1u8, 2, 3][..]),
        Some(&[1u8, 2, 3][..]),
        Some(&[1u8, 2, 3][..]),
    ];
    assert_eq!(geometry.recover_mirror_block(&copies), Ok(vec![1, 2, 3]));

    let copies = [None, None, Some(&[4u8, 5][..]), Some(&[4u8, 5][..])];
    assert_eq!(geometry.recover_mirror_block(&copies), Ok(vec![4, 5]));

    let copies = [None, None, None, Some(&[6u8][..])];
    assert_eq!(geometry.recover_mirror_block(&copies), Ok(vec![6]));
}

#[test]
fn raid10_recovers_from_the_surviving_pair_member() {
    let geometry = geometry(RaidLevel::Raid10, 6);
    let copies = [None, Some(&[9u8, 8, 7][..])];
    assert_eq!(geometry.recover_mirror_block(&copies), Ok(vec![9, 8, 7]));

    let copies = [Some(&[1u8][..]), None];
    assert_eq!(geometry.recover_mirror_block(&copies), Ok(vec![1]));

    let copies = [Some(&[1u8][..]), Some(&[1u8][..])];
    assert_eq!(geometry.recover_mirror_block(&copies), Ok(vec![1]));
}

#[test]
fn zero_length_mirror_blocks_are_valid() {
    let raid1 = geometry(RaidLevel::Raid1, 2);
    let copies = [Some(&[][..]), None];
    assert_eq!(raid1.recover_mirror_block(&copies), Ok(Vec::new()));

    let raid10 = geometry(RaidLevel::Raid10, 4);
    let copies = [None, Some(&[][..])];
    assert_eq!(raid10.recover_mirror_block(&copies), Ok(Vec::new()));
}

#[test]
fn all_missing_mirror_copies_are_unrecoverable() {
    let raid1 = geometry(RaidLevel::Raid1, 3);
    assert_eq!(
        raid1.recover_mirror_block(&[None, None, None]),
        Err(CodeError::TooManyErasures)
    );
    let raid10 = geometry(RaidLevel::Raid10, 4);
    assert_eq!(
        raid10.recover_mirror_block(&[None, None]),
        Err(CodeError::TooManyErasures)
    );
}

#[test]
fn copy_count_must_match_the_geometry() {
    let raid1 = geometry(RaidLevel::Raid1, 4);
    assert_eq!(
        raid1.recover_mirror_block(&[Some(&[1u8][..]), Some(&[1u8][..])]),
        Err(CodeError::CopyCountMismatch {
            expected: 4,
            actual: 2
        })
    );
    let raid10 = geometry(RaidLevel::Raid10, 6);
    let block = [1u8];
    assert_eq!(
        raid10.recover_mirror_block(&[Some(&block), Some(&block), Some(&block), Some(&block)]),
        Err(CodeError::CopyCountMismatch {
            expected: 2,
            actual: 4
        })
    );
}

#[test]
fn present_mirror_copies_must_agree_on_length() {
    let geometry = geometry(RaidLevel::Raid10, 4);
    assert_eq!(
        geometry.recover_mirror_block(&[Some(&[1u8, 2, 3][..]), Some(&[1u8][..])]),
        Err(CodeError::BlockLengthMismatch {
            expected: 3,
            actual: 1
        })
    );
    assert_eq!(
        geometry.recover_mirror_block(&[None, Some(&[1u8][..])]),
        Ok(vec![1])
    );
    // A valid first copy does not hide a malformed later copy.
    assert_eq!(
        geometry.recover_mirror_block(&[Some(&[1u8, 2][..]), Some(&[1u8, 2, 3][..])]),
        Err(CodeError::BlockLengthMismatch {
            expected: 2,
            actual: 3
        })
    );
}

#[test]
fn non_mirror_levels_reject_mirror_recovery() {
    let cases = [
        (RaidLevel::NonRaid, 1),
        (RaidLevel::Raid0, 2),
        (RaidLevel::Raid4, 3),
        (RaidLevel::Raid5, 3),
        (RaidLevel::Raid6, 4),
        (RaidLevel::Raid6Plus, 4),
    ];
    for (level, members) in cases {
        let geometry = geometry(level, members);
        assert_eq!(
            geometry.recover_mirror_block(&[Some(&[0u8][..])]),
            Err(CodeError::NotMirrorLevel),
            "{level:?}"
        );
    }
}
