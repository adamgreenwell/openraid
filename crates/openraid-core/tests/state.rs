use openraid_core::{
    ArrayEvent, ArrayMachine, ArrayPhase, Geometry, ImportEvidence, ImportProblem, MemberState,
    RaidLevel, StateError, WriteAccess, evaluate_import,
};

fn geometry(level: RaidLevel, members: u16) -> Geometry {
    Geometry::new(level, members, 16).expect("valid geometry")
}

fn import_states(geometry: Geometry, states: &[MemberState]) -> ArrayMachine {
    assert_eq!(states.len(), usize::from(geometry.members()));
    let mut machine = ArrayMachine::new(geometry);
    for (member, state) in states.iter().enumerate() {
        machine
            .observe_member(member as u16, *state)
            .expect("observation");
    }
    machine
}

#[test]
fn every_level_imports_clean_when_all_members_are_in_sync() {
    let cases = [
        (RaidLevel::NonRaid, 1),
        (RaidLevel::Raid0, 4),
        (RaidLevel::Raid1, 2),
        (RaidLevel::Raid4, 5),
        (RaidLevel::Raid5, 4),
        (RaidLevel::Raid6, 6),
        (RaidLevel::Raid6Plus, 6),
        (RaidLevel::Raid10, 6),
    ];
    for (level, members) in cases {
        let geometry = geometry(level, members);
        let states = vec![MemberState::InSync; usize::from(members)];
        let mut machine = import_states(geometry, &states);
        assert_eq!(machine.complete_import().unwrap(), ArrayPhase::Clean);
        assert_eq!(machine.phase(), ArrayPhase::Clean);
        assert_eq!(machine.write_access(), WriteAccess::ReadWrite);
        assert!(!machine.degraded_writes_enabled());
        assert_eq!(
            machine.observe_member(0, MemberState::InSync),
            Err(StateError::AlreadyCompleted)
        );
    }
}

#[test]
fn degraded_arrays_default_to_read_only_and_override_is_logged() {
    let geometry = geometry(RaidLevel::Raid5, 4);
    let mut importing = ArrayMachine::new(geometry);
    assert_eq!(importing.write_access(), WriteAccess::ReadOnly);
    assert_eq!(
        importing.enable_degraded_writes(),
        Err(StateError::ImportInProgress)
    );

    let mut machine = import_states(
        geometry,
        &[
            MemberState::InSync,
            MemberState::InSync,
            MemberState::InSync,
            MemberState::Missing,
        ],
    );
    assert_eq!(machine.complete_import().unwrap(), ArrayPhase::Degraded);
    assert_eq!(machine.write_access(), WriteAccess::ReadOnly);
    machine.enable_degraded_writes().unwrap();
    assert_eq!(machine.write_access(), WriteAccess::ReadWrite);
    assert!(machine.degraded_writes_enabled());
    assert!(
        machine
            .history()
            .contains(&ArrayEvent::DegradedWritesEnabled)
    );

    machine.member_returned_in_sync(3).unwrap();
    assert_eq!(machine.phase(), ArrayPhase::Clean);
    assert_eq!(machine.write_access(), WriteAccess::ReadWrite);
    assert!(!machine.degraded_writes_enabled());
    assert_eq!(
        machine.history().last(),
        Some(&ArrayEvent::DegradedWritesDisabled)
    );
}

#[test]
fn a_degraded_write_override_is_cleared_when_the_array_fails() {
    let geometry = geometry(RaidLevel::Raid5, 4);
    let mut machine = import_states(geometry, &[MemberState::InSync; 4]);
    assert_eq!(machine.complete_import().unwrap(), ArrayPhase::Clean);
    machine.member_failed(0).unwrap();
    assert_eq!(machine.phase(), ArrayPhase::Degraded);
    machine.enable_degraded_writes().unwrap();
    assert_eq!(machine.write_access(), WriteAccess::ReadWrite);
    machine.member_failed(1).unwrap();
    assert_eq!(machine.phase(), ArrayPhase::Failed);
    assert_eq!(machine.write_access(), WriteAccess::ReadOnly);
    assert!(!machine.degraded_writes_enabled());
    assert_eq!(
        machine.enable_degraded_writes(),
        Err(StateError::ArrayFailed)
    );
    assert_eq!(
        machine.member_returned_in_sync(1),
        Err(StateError::ArrayFailed)
    );
}

#[test]
fn incomplete_and_duplicate_import_observations_are_rejected() {
    let geometry = geometry(RaidLevel::Raid5, 4);
    let mut machine = ArrayMachine::new(geometry);
    machine.observe_member(0, MemberState::InSync).unwrap();
    assert_eq!(
        machine.observe_member(0, MemberState::InSync),
        Err(StateError::DuplicateMember)
    );
    assert_eq!(
        machine.observe_member(1, MemberState::Rebuilding),
        Err(StateError::InvalidObservation)
    );
    assert_eq!(
        machine.observe_member(4, MemberState::InSync),
        Err(StateError::InvalidMember)
    );
    assert_eq!(
        machine.complete_import(),
        Err(StateError::IncompleteObservation)
    );
    assert_eq!(machine.phase(), ArrayPhase::Importing);
    assert_eq!(machine.write_access(), WriteAccess::ReadOnly);
    assert_eq!(machine.begin_rebuild(1), Err(StateError::ImportInProgress));
}

#[test]
fn rebuild_flow_restores_clean_state_and_default_policy() {
    let geometry = geometry(RaidLevel::Raid6, 5);
    let mut machine = import_states(geometry, &[MemberState::InSync; 5]);
    assert_eq!(machine.complete_import().unwrap(), ArrayPhase::Clean);
    machine.member_departed(4).unwrap();
    assert_eq!(machine.phase(), ArrayPhase::Degraded);
    assert_eq!(machine.member_state(4), Some(MemberState::Missing));
    machine.begin_rebuild(4).unwrap();
    assert_eq!(machine.phase(), ArrayPhase::Rebuilding);
    assert_eq!(machine.member_state(4), Some(MemberState::Rebuilding));
    assert_eq!(machine.write_access(), WriteAccess::ReadOnly);
    machine.enable_degraded_writes().unwrap();
    assert_eq!(machine.write_access(), WriteAccess::ReadWrite);
    assert_eq!(machine.begin_rebuild(3), Err(StateError::RebuildInProgress));
    machine.finish_rebuild(4).unwrap();
    assert_eq!(machine.phase(), ArrayPhase::Clean);
    assert_eq!(machine.member_state(4), Some(MemberState::InSync));
    assert!(!machine.degraded_writes_enabled());
    assert_eq!(
        machine.finish_rebuild(4),
        Err(StateError::NoRebuildInProgress)
    );
}

#[test]
fn failure_during_rebuild_fails_closed() {
    let geometry = geometry(RaidLevel::Raid6, 5);
    let mut machine = import_states(geometry, &[MemberState::InSync; 5]);
    machine.complete_import().unwrap();
    machine.member_departed(4).unwrap();
    machine.begin_rebuild(4).unwrap();
    assert_eq!(machine.phase(), ArrayPhase::Rebuilding);
    machine.member_failed(3).unwrap();
    assert_eq!(machine.phase(), ArrayPhase::Rebuilding);
    assert_eq!(machine.member_state(3), Some(MemberState::Quarantined));
    machine.member_failed(2).unwrap();
    assert_eq!(machine.phase(), ArrayPhase::Failed);
    assert_eq!(machine.finish_rebuild(4), Err(StateError::ArrayFailed));
}

#[test]
fn aborting_a_rebuild_quarantines_the_incomplete_member() {
    let geometry = geometry(RaidLevel::Raid1, 2);
    let mut machine = import_states(geometry, &[MemberState::InSync; 2]);
    machine.complete_import().unwrap();
    machine.member_departed(1).unwrap();
    machine.begin_rebuild(1).unwrap();
    machine.abort_rebuild(1).unwrap();
    assert_eq!(machine.member_state(1), Some(MemberState::Quarantined));
    assert_eq!(machine.phase(), ArrayPhase::Degraded);
    assert_eq!(
        machine.abort_rebuild(1),
        Err(StateError::NoRebuildInProgress)
    );
}

#[test]
fn stale_members_are_not_in_sync_and_may_be_rebuilt() {
    let geometry = geometry(RaidLevel::Raid1, 2);
    let mut machine = import_states(geometry, &[MemberState::InSync, MemberState::Stale]);
    assert_eq!(machine.complete_import().unwrap(), ArrayPhase::Degraded);
    assert_eq!(machine.write_access(), WriteAccess::ReadOnly);
    machine.begin_rebuild(1).unwrap();
    assert_eq!(machine.member_state(1), Some(MemberState::Rebuilding));
    machine.finish_rebuild(1).unwrap();
    assert_eq!(machine.phase(), ArrayPhase::Clean);
}

#[test]
fn duplicate_arrivals_do_not_replace_a_present_member() {
    let geometry = geometry(RaidLevel::Raid5, 4);
    let mut machine = import_states(geometry, &[MemberState::InSync; 4]);
    machine.complete_import().unwrap();
    assert_eq!(
        machine.member_returned_in_sync(0),
        Err(StateError::DuplicateMember)
    );
    assert_eq!(
        machine.member_returned_stale(0),
        Err(StateError::DuplicateMember)
    );
    assert_eq!(machine.member_state(0), Some(MemberState::InSync));
    machine.member_departed(3).unwrap();
    machine.member_returned_stale(3).unwrap();
    assert_eq!(machine.member_state(3), Some(MemberState::Stale));
    machine.member_returned_in_sync(3).unwrap();
    assert_eq!(machine.phase(), ArrayPhase::Clean);
}

#[test]
fn raid10_availability_requires_one_live_member_per_pair() {
    let geometry = geometry(RaidLevel::Raid10, 4);
    let mut failed = import_states(
        geometry,
        &[
            MemberState::InSync,
            MemberState::Missing,
            MemberState::InSync,
            MemberState::Missing,
        ],
    );
    assert_eq!(failed.complete_import().unwrap(), ArrayPhase::Failed);

    let mut degraded = import_states(
        geometry,
        &[
            MemberState::InSync,
            MemberState::InSync,
            MemberState::InSync,
            MemberState::Missing,
        ],
    );
    assert_eq!(degraded.complete_import().unwrap(), ArrayPhase::Degraded);
    assert_eq!(degraded.write_access(), WriteAccess::ReadOnly);
}

fn evidence(member_index: u16, generation: u64, array_uuid: u8) -> ImportEvidence {
    ImportEvidence {
        member_index,
        generation,
        array_uuid: [array_uuid; 16],
    }
}

#[test]
fn import_evidence_selects_highest_generation_and_marks_stale_members() {
    let geometry = geometry(RaidLevel::Raid5, 4);
    let clean = evaluate_import(
        &geometry,
        &[
            evidence(0, 5, 1),
            evidence(1, 5, 1),
            evidence(2, 5, 1),
            evidence(3, 5, 1),
        ],
    )
    .unwrap();
    assert_eq!(clean.generation, 5);
    assert_eq!(clean.phase, ArrayPhase::Clean);

    let degraded = evaluate_import(
        &geometry,
        &[
            evidence(0, 5, 1),
            evidence(1, 5, 1),
            evidence(2, 5, 1),
            evidence(3, 4, 1),
        ],
    )
    .unwrap();
    assert_eq!(degraded.generation, 5);
    assert_eq!(degraded.phase, ArrayPhase::Degraded);

    let failed = evaluate_import(
        &geometry,
        &[
            evidence(0, 5, 1),
            evidence(1, 5, 1),
            evidence(2, 4, 1),
            evidence(3, 4, 1),
        ],
    )
    .unwrap();
    assert_eq!(failed.generation, 5);
    assert_eq!(failed.phase, ArrayPhase::Failed);
}

#[test]
fn import_evidence_rejects_duplicates_split_brain_and_ambiguity() {
    let geometry = geometry(RaidLevel::Raid5, 4);
    assert_eq!(
        evaluate_import(&geometry, &[]),
        Err(ImportProblem::NoEvidence)
    );
    assert_eq!(
        evaluate_import(
            &geometry,
            &[
                evidence(0, 1, 1),
                evidence(0, 1, 1),
                evidence(2, 1, 1),
                evidence(3, 1, 1)
            ]
        ),
        Err(ImportProblem::DuplicateMember)
    );
    assert_eq!(
        evaluate_import(
            &geometry,
            &[
                evidence(0, 1, 1),
                evidence(1, 1, 2),
                evidence(2, 1, 1),
                evidence(3, 1, 1)
            ]
        ),
        Err(ImportProblem::SplitBrain)
    );
    assert_eq!(
        evaluate_import(&geometry, &[evidence(4, 1, 1)]),
        Err(ImportProblem::InvalidMember)
    );
    assert_eq!(
        evaluate_import(
            &geometry,
            &[
                evidence(0, 0, 1),
                evidence(1, 1, 1),
                evidence(2, 1, 1),
                evidence(3, 1, 1)
            ]
        ),
        Err(ImportProblem::InvalidEvidence)
    );
    assert_eq!(
        evaluate_import(
            &geometry,
            &[
                ImportEvidence {
                    member_index: 0,
                    generation: 1,
                    array_uuid: [0u8; 16],
                },
                evidence(1, 1, 1),
                evidence(2, 1, 1),
                evidence(3, 1, 1)
            ]
        ),
        Err(ImportProblem::InvalidEvidence)
    );
}
