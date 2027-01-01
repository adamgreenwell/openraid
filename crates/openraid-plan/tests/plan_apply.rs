use openraid_core::{ArrayPhase, Geometry, MemberState, RaidLevel};
use openraid_plan::{
    AffectedArea, ApplyError, AuditLog, Confirmation, MemberIdentity, MemberSnapshot, Plan,
    PlanError, PlanOperation, PlanRequest, PlanWarning, WorldSnapshot, apply_plan,
};

fn uuid(value: u8) -> [u8; 16] {
    let mut bytes = [0u8; 16];
    bytes[0] = value;
    bytes[15] = value;
    bytes
}

fn fingerprint(value: u8) -> [u8; 32] {
    let mut bytes = [0u8; 32];
    bytes[0] = value;
    bytes[31] = value;
    bytes
}

fn identity(value: u8) -> MemberIdentity {
    MemberIdentity::new(uuid(value), fingerprint(value))
}

fn member(value: u8, member_blocks: u64, state: MemberState) -> MemberSnapshot {
    MemberSnapshot {
        member_uuid: uuid(value),
        device_fingerprint: fingerprint(value),
        member_blocks,
        state,
        generation: 0,
    }
}

fn geometry() -> Geometry {
    Geometry::new(RaidLevel::Raid5, 4, 2).expect("geometry")
}

fn world_with_unassigned() -> WorldSnapshot {
    WorldSnapshot {
        arrays: Vec::new(),
        unassigned_members: (1..=4)
            .map(|value| member(value, 1024, MemberState::InSync))
            .collect(),
        revision: 0,
    }
}

fn create_request() -> PlanRequest {
    PlanRequest::CreateArray {
        array_uuid: uuid(100),
        geometry: geometry(),
        members: (1..=4).map(identity).collect(),
    }
}

fn created_world() -> WorldSnapshot {
    let mut world = world_with_unassigned();
    let plan = Plan::generate(&create_request(), &world).expect("create plan");
    let confirmation = plan.confirm(0, 60).expect("confirmation");
    apply_plan(
        &plan,
        &confirmation,
        &mut world,
        0,
        "setup",
        &mut AuditLog::new(),
    )
    .expect("apply create");
    world
}

fn created_custom_world(
    geometry: Geometry,
    array_uuid: [u8; 16],
    member_values: &[u8],
) -> WorldSnapshot {
    let mut world = WorldSnapshot {
        arrays: Vec::new(),
        unassigned_members: member_values
            .iter()
            .map(|value| member(*value, 1024, MemberState::InSync))
            .collect(),
        revision: 0,
    };
    let plan = Plan::generate(
        &PlanRequest::CreateArray {
            array_uuid,
            geometry,
            members: member_values.iter().map(|value| identity(*value)).collect(),
        },
        &world,
    )
    .expect("custom create plan");
    apply_plan(
        &plan,
        &plan.confirm(0, 60).expect("confirmation"),
        &mut world,
        0,
        "setup",
        &mut AuditLog::new(),
    )
    .expect("custom create apply");
    world
}

#[test]
fn create_plan_contains_identity_state_ranges_warnings_and_digest() {
    let world = world_with_unassigned();
    let plan = Plan::generate(&create_request(), &world).expect("plan");
    assert_eq!(plan.observations.len(), 4);
    for (observation, value) in plan.observations.iter().zip(1..=4u8) {
        assert_eq!(observation.identity, identity(value));
        assert_eq!(observation.state, MemberState::InSync);
        assert_eq!(observation.member_blocks, 1024);
    }
    assert_eq!(plan.affected_ranges.len(), 8);
    for (index, value) in (1..=4u8).enumerate() {
        let first = plan.affected_ranges[index * 2];
        assert_eq!(first.member_uuid, uuid(value));
        assert_eq!(first.area, AffectedArea::Metadata);
        assert_eq!((first.start_block, first.block_count), (0, 16));
        let second = plan.affected_ranges[index * 2 + 1];
        assert_eq!(second.member_uuid, uuid(value));
        assert_eq!(second.area, AffectedArea::Metadata);
        assert_eq!((second.start_block, second.block_count), (1008, 16));
    }
    assert_eq!(plan.warnings, vec![PlanWarning::MetadataOnlyOperation]);
    // 1024 total blocks - 32 metadata = 992 data blocks; 496 complete
    // stripes of 2; six payload blocks per stripe.
    assert_eq!(plan.capacity_blocks, Some(2976));
    assert_eq!(plan.state_digest, world.digest());
    assert_eq!(plan.digest, plan.computed_digest());
    assert_ne!(plan.digest, [0u8; 32]);

    let again = Plan::generate(&create_request(), &world).expect("plan");
    assert_eq!(again, plan);

    let raid0 = Geometry::new(RaidLevel::Raid0, 4, 2).expect("geometry");
    let plan = Plan::generate(
        &PlanRequest::CreateArray {
            array_uuid: uuid(100),
            geometry: raid0,
            members: (1..=4).map(identity).collect(),
        },
        &world,
    )
    .expect("RAID 0 plan");
    assert_eq!(plan.capacity_blocks, Some(3968));
    assert_eq!(
        plan.warnings,
        vec![
            PlanWarning::MetadataOnlyOperation,
            PlanWarning::NoRedundancy
        ]
    );
}

#[test]
fn apply_create_mutates_world_and_records_audit() {
    let mut world = world_with_unassigned();
    let before = world.digest();
    let plan = Plan::generate(&create_request(), &world).expect("plan");
    let confirmation = plan.confirm(100, 60).expect("confirmation");
    let mut audit = AuditLog::new();
    let entry =
        apply_plan(&plan, &confirmation, &mut world, 160, "alice", &mut audit).expect("apply");

    assert_eq!(entry.sequence, 1);
    assert_eq!(entry.timestamp, 160);
    assert_eq!(entry.actor, "alice");
    assert_eq!(entry.plan_digest, plan.digest);
    assert_eq!(entry.state_digest_before, before);
    assert_eq!(entry.state_digest_after, world.digest());
    assert_ne!(entry.state_digest_before, entry.state_digest_after);
    assert_eq!(audit.entries(), std::slice::from_ref(&entry));
    assert_eq!(world.revision, 1);
    assert!(world.unassigned_members.is_empty());
    assert_eq!(world.arrays.len(), 1);
    let array = &world.arrays[0];
    assert_eq!(array.array_uuid, uuid(100));
    assert_eq!(array.geometry, geometry());
    assert_eq!(array.phase, ArrayPhase::Clean);
    assert!(!array.degraded_writes_enabled);
    assert_eq!(array.generation, 1);
    assert_eq!(array.members.len(), 4);
    for (index, value) in (1..=4u8).enumerate() {
        assert_eq!(array.members[index].member_uuid, uuid(value));
        assert_eq!(array.members[index].state, MemberState::InSync);
        assert_eq!(array.members[index].generation, 1);
    }

    // Replaying the same plan and confirmation fails as stale, with no new
    // audit entry or world mutation.
    let snapshot = world.clone();
    assert_eq!(
        apply_plan(&plan, &confirmation, &mut world, 160, "alice", &mut audit),
        Err(ApplyError::StaleState)
    );
    assert_eq!(world, snapshot);
    assert_eq!(audit.entries().len(), 1);
}

#[test]
fn confirmation_ttl_binding_and_expiry_are_enforced() {
    let world = world_with_unassigned();
    let plan = Plan::generate(&create_request(), &world).expect("plan");
    assert_eq!(
        plan.confirm(100, 0),
        Err(PlanError::InvalidConfirmationLifetime)
    );
    assert_eq!(
        plan.confirm(100, 301),
        Err(PlanError::InvalidConfirmationLifetime)
    );
    let max = plan.confirm(100, 300).expect("max TTL");
    assert_eq!((max.issued_at, max.expires_at), (100, 400));

    let mut world_a = world.clone();
    let mut audit = AuditLog::new();
    let mut wrong_digest = plan.confirm(100, 60).expect("confirmation");
    wrong_digest.plan_digest[0] ^= 1;
    assert_eq!(
        apply_plan(&plan, &wrong_digest, &mut world_a, 120, "alice", &mut audit),
        Err(ApplyError::ConfirmationDigestMismatch)
    );

    let mut world_b = world.clone();
    assert_eq!(
        apply_plan(
            &plan,
            &plan.confirm(100, 60).expect("confirmation"),
            &mut world_b,
            99,
            "alice",
            &mut AuditLog::new()
        ),
        Err(ApplyError::ConfirmationNotYetValid)
    );
    assert_eq!(
        apply_plan(
            &plan,
            &plan.confirm(100, 60).expect("confirmation"),
            &mut world_b,
            161,
            "alice",
            &mut AuditLog::new()
        ),
        Err(ApplyError::ConfirmationExpired)
    );
    // The expiry instant itself is still valid.
    apply_plan(
        &plan,
        &plan.confirm(100, 60).expect("confirmation"),
        &mut world_b,
        160,
        "alice",
        &mut AuditLog::new(),
    )
    .expect("apply at expiry");

    let bad = Confirmation {
        plan_digest: plan.digest,
        issued_at: 100,
        expires_at: 100,
    };
    assert_eq!(
        apply_plan(
            &plan,
            &bad,
            &mut world.clone(),
            100,
            "alice",
            &mut AuditLog::new()
        ),
        Err(ApplyError::InvalidConfirmation)
    );
    let too_long = Confirmation {
        plan_digest: plan.digest,
        issued_at: 100,
        expires_at: 401,
    };
    assert_eq!(
        apply_plan(
            &plan,
            &too_long,
            &mut world.clone(),
            120,
            "alice",
            &mut AuditLog::new()
        ),
        Err(ApplyError::InvalidConfirmation)
    );
}

#[test]
fn tampered_and_forged_plans_are_rejected() {
    let world = world_with_unassigned();
    let plan = Plan::generate(&create_request(), &world).expect("plan");
    let confirmation = plan.confirm(100, 60).expect("confirmation");
    let mut tampered = plan.clone();
    tampered.capacity_blocks = Some(1);
    let mut world_a = world.clone();
    let mut audit = AuditLog::new();
    assert_eq!(
        apply_plan(
            &tampered,
            &confirmation,
            &mut world_a,
            120,
            "alice",
            &mut audit
        ),
        Err(ApplyError::PlanTampered)
    );
    assert_eq!(world_a, world);
    assert!(audit.entries().is_empty());

    // A forged plan whose digest and confirmation were recomputed still fails
    // because apply regenerates the plan from current state.
    let mut forged = plan.clone();
    forged.capacity_blocks = Some(1);
    forged.digest = forged.computed_digest();
    let forged_confirmation = forged.confirm(100, 60).expect("confirmation");
    let mut world_b = world.clone();
    assert_eq!(
        apply_plan(
            &forged,
            &forged_confirmation,
            &mut world_b,
            120,
            "alice",
            &mut audit
        ),
        Err(ApplyError::PlanMismatch)
    );
    assert_eq!(world_b, world);
    assert!(audit.entries().is_empty());
}

#[test]
fn stale_world_state_is_rejected() {
    let mut world = world_with_unassigned();
    let plan = Plan::generate(&create_request(), &world).expect("plan");
    let confirmation = plan.confirm(100, 60).expect("confirmation");
    world.unassigned_members[0].generation += 1;
    let snapshot = world.clone();
    assert_eq!(
        apply_plan(
            &plan,
            &confirmation,
            &mut world,
            120,
            "alice",
            &mut AuditLog::new()
        ),
        Err(ApplyError::StaleState)
    );
    assert_eq!(world, snapshot);
}

#[test]
fn create_validates_identity_geometry_and_capacity() {
    let world = world_with_unassigned();
    let members: Vec<MemberIdentity> = (1..=4).map(identity).collect();
    assert_eq!(
        Plan::generate(
            &PlanRequest::CreateArray {
                array_uuid: [0u8; 16],
                geometry: geometry(),
                members: members.clone(),
            },
            &world
        ),
        Err(PlanError::EmptyArrayUuid)
    );
    assert_eq!(
        Plan::generate(
            &PlanRequest::CreateArray {
                array_uuid: uuid(100),
                geometry: geometry(),
                members: members[..3].to_vec(),
            },
            &world
        ),
        Err(PlanError::GeometryMemberMismatch)
    );
    let mut bad_identity = members.clone();
    bad_identity[0] = MemberIdentity::new([0u8; 16], fingerprint(1));
    assert_eq!(
        Plan::generate(
            &PlanRequest::CreateArray {
                array_uuid: uuid(100),
                geometry: geometry(),
                members: bad_identity,
            },
            &world
        ),
        Err(PlanError::InvalidMemberIdentity)
    );
    let mut duplicate = members.clone();
    duplicate[1] = duplicate[0];
    assert_eq!(
        Plan::generate(
            &PlanRequest::CreateArray {
                array_uuid: uuid(100),
                geometry: geometry(),
                members: duplicate,
            },
            &world
        ),
        Err(PlanError::DuplicateMemberIdentity)
    );

    let mut missing = world.clone();
    missing.unassigned_members[0].state = MemberState::Missing;
    assert_eq!(
        Plan::generate(
            &PlanRequest::CreateArray {
                array_uuid: uuid(100),
                geometry: geometry(),
                members: members.clone(),
            },
            &missing
        ),
        Err(PlanError::MemberNotAvailable)
    );
    let mut unequal = world.clone();
    unequal.unassigned_members[1].member_blocks = 2048;
    assert_eq!(
        Plan::generate(
            &PlanRequest::CreateArray {
                array_uuid: uuid(100),
                geometry: geometry(),
                members: members.clone(),
            },
            &unequal
        ),
        Err(PlanError::UnequalMemberCapacity)
    );
    let mut too_small = world.clone();
    for member in &mut too_small.unassigned_members {
        member.member_blocks = 63;
    }
    assert_eq!(
        Plan::generate(
            &PlanRequest::CreateArray {
                array_uuid: uuid(100),
                geometry: geometry(),
                members: members.clone(),
            },
            &too_small
        ),
        Err(PlanError::MemberCapacityTooSmall)
    );

    let existing = created_world();
    assert_eq!(
        Plan::generate(&create_request(), &existing),
        Err(PlanError::ArrayAlreadyExists)
    );
    let unassigned_conflict = WorldSnapshot {
        arrays: existing.arrays.clone(),
        unassigned_members: world.unassigned_members.clone(),
        revision: 0,
    };
    assert_eq!(
        Plan::generate(
            &PlanRequest::CreateArray {
                array_uuid: uuid(101),
                geometry: geometry(),
                members: members.clone(),
            },
            &unassigned_conflict
        ),
        Err(PlanError::MemberNotAvailable)
    );
}

#[test]
fn delete_plan_clears_present_members_and_reports_unavailable_ones() {
    let mut world = created_world();
    let request = PlanRequest::DeleteArray {
        array_uuid: uuid(100),
    };
    let plan = Plan::generate(&request, &world).expect("delete plan");
    assert_eq!(plan.observations.len(), 4);
    assert_eq!(plan.affected_ranges.len(), 8);
    assert_eq!(plan.warnings, vec![PlanWarning::ArrayMetadataWillBeCleared]);
    assert_eq!(plan.capacity_blocks, None);
    let confirmation = plan.confirm(10, 60).expect("confirmation");
    let mut audit = AuditLog::new();
    let entry =
        apply_plan(&plan, &confirmation, &mut world, 20, "bob", &mut audit).expect("apply delete");
    assert_eq!(entry.sequence, 1);
    assert!(world.arrays.is_empty());
    assert_eq!(world.unassigned_members.len(), 4);
    assert!(
        world
            .unassigned_members
            .iter()
            .all(|member| member.state == MemberState::InSync)
    );

    // Deleting an array with one missing member only plans metadata writes for
    // the present members and warns about the unavailable one.
    let mut degraded = created_world();
    degraded.arrays[0].members[2].state = MemberState::Missing;
    let plan = Plan::generate(&request, &degraded).expect("delete plan");
    assert_eq!(plan.affected_ranges.len(), 6);
    assert_eq!(
        plan.warnings,
        vec![
            PlanWarning::ArrayMetadataWillBeCleared,
            PlanWarning::UnavailableMembersNotModified { count: 1 }
        ]
    );
    let mut after = degraded.clone();
    apply_plan(
        &plan,
        &plan.confirm(10, 60).expect("confirmation"),
        &mut after,
        20,
        "bob",
        &mut AuditLog::new(),
    )
    .expect("apply delete");
    assert!(after.arrays.is_empty());
    assert!(
        after
            .unassigned_members
            .iter()
            .any(|member| member.state == MemberState::Missing)
    );
}

#[test]
fn erase_requires_clean_array_and_lists_data_area_ranges() {
    let mut world = created_world();
    let request = PlanRequest::EraseVolume {
        array_uuid: uuid(100),
    };
    let plan = Plan::generate(&request, &world).expect("erase plan");
    assert_eq!(plan.observations.len(), 4);
    assert_eq!(plan.affected_ranges.len(), 4);
    for (index, value) in (1..=4u8).enumerate() {
        let range = plan.affected_ranges[index];
        assert_eq!(range.member_uuid, uuid(value));
        assert_eq!(range.area, AffectedArea::DataArea);
        assert_eq!((range.start_block, range.block_count), (16, 992));
    }
    assert_eq!(
        plan.warnings,
        vec![PlanWarning::DataAreaWillBeErased {
            blocks_per_member: 992
        }]
    );
    assert_eq!(plan.capacity_blocks, None);
    let before = world.digest();
    let confirmation = plan.confirm(10, 60).expect("confirmation");
    let mut audit = AuditLog::new();
    let entry =
        apply_plan(&plan, &confirmation, &mut world, 20, "carol", &mut audit).expect("apply erase");
    assert_eq!(entry.state_digest_before, before);
    assert_ne!(entry.state_digest_after, before);
    assert_eq!(world.revision, 2);
    assert!(
        world.arrays[0]
            .members
            .iter()
            .all(|member| member.state == MemberState::InSync)
    );

    // Replay after the revision bump is stale.
    assert_eq!(
        apply_plan(&plan, &confirmation, &mut world, 21, "carol", &mut audit),
        Err(ApplyError::StaleState)
    );

    let mut degraded = created_world();
    degraded.arrays[0].phase = ArrayPhase::Degraded;
    degraded.arrays[0].members[3].state = MemberState::Missing;
    assert_eq!(
        Plan::generate(&request, &degraded),
        Err(PlanError::InvalidArrayState)
    );
    assert_eq!(
        Plan::generate(
            &PlanRequest::EraseVolume {
                array_uuid: uuid(200)
            },
            &world
        ),
        Err(PlanError::ArrayNotFound)
    );
}

#[test]
fn degraded_write_override_is_planned_applied_and_reversed() {
    let mut world = created_world();
    world.arrays[0].phase = ArrayPhase::Degraded;
    world.arrays[0].members[3].state = MemberState::Missing;
    let enable = PlanRequest::SetDegradedWrites {
        array_uuid: uuid(100),
        enabled: true,
    };
    let plan = Plan::generate(&enable, &world).expect("enable plan");
    assert!(plan.affected_ranges.is_empty());
    assert!(
        plan.observations
            .iter()
            .any(|observation| observation.state == MemberState::Missing)
    );
    assert_eq!(
        plan.warnings,
        vec![
            PlanWarning::ExplicitDegradedWrites,
            PlanWarning::DegradedArray
        ]
    );
    let mut audit = AuditLog::new();
    apply_plan(
        &plan,
        &plan.confirm(10, 60).expect("confirmation"),
        &mut world,
        20,
        "dave",
        &mut audit,
    )
    .expect("apply enable");
    assert!(world.arrays[0].degraded_writes_enabled);
    assert_eq!(audit.entries().len(), 1);

    // Enabling again is rejected; disabling produces an empty warning list.
    assert_eq!(
        Plan::generate(&enable, &world),
        Err(PlanError::InvalidArrayState)
    );
    let disable = PlanRequest::SetDegradedWrites {
        array_uuid: uuid(100),
        enabled: false,
    };
    let plan = Plan::generate(&disable, &world).expect("disable plan");
    assert!(plan.warnings.is_empty());
    apply_plan(
        &plan,
        &plan.confirm(30, 60).expect("confirmation"),
        &mut world,
        40,
        "dave",
        &mut audit,
    )
    .expect("apply disable");
    assert!(!world.arrays[0].degraded_writes_enabled);
    assert_eq!(audit.entries().len(), 2);
    assert_eq!(audit.entries()[1].sequence, 2);
    assert_eq!(audit.entries()[1].actor, "dave");

    assert_eq!(
        Plan::generate(&disable, &world),
        Err(PlanError::InvalidArrayState)
    );
    let clean = created_world();
    assert_eq!(
        Plan::generate(&enable, &clean),
        Err(PlanError::InvalidArrayState)
    );
}

#[test]
fn world_digest_is_order_stable_for_arrays_but_not_member_order() {
    let base = created_world();
    let mut reordered = base.clone();
    reordered.unassigned_members.reverse();
    reordered.revision = base.revision;
    assert_eq!(base.digest(), reordered.digest());

    let mut changed_revision = base.clone();
    changed_revision.revision += 1;
    assert_ne!(base.digest(), changed_revision.digest());

    let mut changed_state = base.clone();
    changed_state.arrays[0].members[0].state = MemberState::Stale;
    assert_ne!(base.digest(), changed_state.digest());

    let mut swapped_members = base.clone();
    swapped_members.arrays[0].members.swap(0, 1);
    assert_ne!(base.digest(), swapped_members.digest());

    let mut with_unassigned_order = base.clone();
    with_unassigned_order.unassigned_members = vec![
        member(6, 1024, MemberState::InSync),
        member(5, 1024, MemberState::InSync),
    ];
    let mut other_order = with_unassigned_order.clone();
    other_order.unassigned_members.reverse();
    assert_eq!(with_unassigned_order.digest(), other_order.digest());
}

#[test]
fn maintenance_plans_target_unassigned_members_and_clear_generation() {
    // Certify and zero affect the whole device; quick-zero only metadata.
    for (request, area, count, warning) in [
        (
            PlanRequest::CertifyDevice {
                member: identity(1),
            },
            AffectedArea::WholeDevice,
            1024u64,
            PlanWarning::DeviceDataWillBeOverwritten,
        ),
        (
            PlanRequest::ZeroDevice {
                member: identity(1),
            },
            AffectedArea::WholeDevice,
            1024u64,
            PlanWarning::DeviceDataWillBeOverwritten,
        ),
        (
            PlanRequest::QuickZeroDevice {
                member: identity(1),
            },
            AffectedArea::Metadata,
            16u64,
            PlanWarning::OdfMetadataWillBeClearedByQuickZero,
        ),
    ] {
        let mut world = world_with_unassigned();
        let plan = Plan::generate(&request, &world).expect("maintenance plan");
        assert_eq!(plan.observations.len(), 1);
        assert_eq!(plan.observations[0].identity, identity(1));
        assert_eq!(plan.observations[0].state, MemberState::InSync);
        assert_eq!(plan.capacity_blocks, None);
        assert_eq!(plan.warnings, vec![warning, PlanWarning::NotSecureErase]);
        if area == AffectedArea::WholeDevice {
            assert_eq!(plan.affected_ranges.len(), 1);
            assert_eq!(plan.affected_ranges[0].area, AffectedArea::WholeDevice);
            assert_eq!(plan.affected_ranges[0].start_block, 0);
            assert_eq!(plan.affected_ranges[0].block_count, count);
        } else {
            assert_eq!(plan.affected_ranges.len(), 2);
            for (index, range) in plan.affected_ranges.iter().enumerate() {
                assert_eq!(range.area, AffectedArea::Metadata);
                assert_eq!(range.block_count, count);
                assert_eq!(range.start_block, if index == 0 { 0 } else { 1008 });
            }
        }
        let confirmation = plan.confirm(10, 60).expect("confirmation");
        let mut audit = AuditLog::new();
        let entry = apply_plan(&plan, &confirmation, &mut world, 20, "erin", &mut audit)
            .expect("apply maintenance");
        assert_eq!(entry.sequence, 1);
        assert_eq!(entry.operation, plan.operation);
        assert_eq!(world.revision, 1);
        assert_eq!(world.unassigned_members.len(), 4);
        assert_eq!(world.unassigned_members[0].generation, 0);
        assert!(world.arrays.is_empty());
    }

    // Members belonging to an array cannot be targeted directly.
    let attached = created_world();
    for request in [
        PlanRequest::CertifyDevice {
            member: identity(1),
        },
        PlanRequest::ZeroDevice {
            member: identity(1),
        },
        PlanRequest::QuickZeroDevice {
            member: identity(1),
        },
    ] {
        assert_eq!(
            Plan::generate(&request, &attached),
            Err(PlanError::MemberNotAvailable)
        );
    }

    let mut missing = world_with_unassigned();
    missing.unassigned_members[0].state = MemberState::Missing;
    assert_eq!(
        Plan::generate(
            &PlanRequest::ZeroDevice {
                member: identity(1)
            },
            &missing
        ),
        Err(PlanError::MemberNotAvailable)
    );
    assert_eq!(
        Plan::generate(
            &PlanRequest::CertifyDevice {
                member: MemberIdentity::new([0u8; 16], fingerprint(1)),
            },
            &missing
        ),
        Err(PlanError::InvalidMemberIdentity)
    );
}

#[test]
fn protection_blocks_delete_and_erase_until_explicitly_unlocked() {
    let mut world = created_world();
    let unprotected_digest = world.digest();
    let protect = PlanRequest::SetProtection {
        array_uuid: uuid(100),
        protected: true,
    };
    let plan = Plan::generate(&protect, &world).expect("protect plan");
    assert_eq!(plan.warnings, vec![PlanWarning::ProtectionWillBeEnabled]);
    assert!(plan.affected_ranges.is_empty());
    assert_eq!(plan.observations.len(), 4);
    assert_eq!(plan.capacity_blocks, None);
    let confirmation = plan.confirm(10, 60).expect("confirmation");
    let mut audit = AuditLog::new();
    apply_plan(&plan, &confirmation, &mut world, 20, "frank", &mut audit).expect("apply protect");
    assert!(world.arrays[0].protected);
    assert_ne!(world.digest(), unprotected_digest);
    assert_eq!(audit.entries().len(), 1);

    // Replaying the protection approval is stale.
    assert_eq!(
        apply_plan(
            &plan,
            &confirmation,
            &mut world,
            21,
            "frank",
            &mut AuditLog::new()
        ),
        Err(ApplyError::StaleState)
    );
    // Re-enabling protection is a no-op and rejected.
    assert_eq!(
        Plan::generate(&protect, &world),
        Err(PlanError::InvalidArrayState)
    );

    // Destructive operations are refused while protected.
    let delete = PlanRequest::DeleteArray {
        array_uuid: uuid(100),
    };
    let erase = PlanRequest::EraseVolume {
        array_uuid: uuid(100),
    };
    assert_eq!(
        Plan::generate(&delete, &world),
        Err(PlanError::ArrayProtected)
    );
    assert_eq!(
        Plan::generate(&erase, &world),
        Err(PlanError::ArrayProtected)
    );

    // Unlocking requires its own reviewed plan and confirmation.
    let unlock = PlanRequest::SetProtection {
        array_uuid: uuid(100),
        protected: false,
    };
    let unlock_plan = Plan::generate(&unlock, &world).expect("unlock plan");
    assert_eq!(
        unlock_plan.warnings,
        vec![PlanWarning::ProtectionWillBeDisabled]
    );
    let unlock_confirmation = unlock_plan.confirm(30, 60).expect("confirmation");
    apply_plan(
        &unlock_plan,
        &unlock_confirmation,
        &mut world,
        40,
        "frank",
        &mut audit,
    )
    .expect("apply unlock");
    assert!(!world.arrays[0].protected);
    assert_eq!(audit.entries().len(), 2);
    assert_eq!(audit.entries()[1].sequence, 2);
    assert_eq!(audit.entries()[1].actor, "frank");

    // Now deletion is allowed again.
    let delete_plan = Plan::generate(&delete, &world).expect("delete plan");
    apply_plan(
        &delete_plan,
        &delete_plan.confirm(50, 60).expect("confirmation"),
        &mut world,
        60,
        "frank",
        &mut AuditLog::new(),
    )
    .expect("apply delete");
    assert!(world.arrays.is_empty());

    assert_eq!(
        Plan::generate(
            &PlanRequest::SetProtection {
                array_uuid: uuid(200),
                protected: true,
            },
            &world
        ),
        Err(PlanError::ArrayNotFound)
    );
}

#[test]
fn world_state_roundtrip_preserves_protection_and_rejects_corruption() {
    let mut world = created_world();
    let protect = PlanRequest::SetProtection {
        array_uuid: uuid(100),
        protected: true,
    };
    let plan = Plan::generate(&protect, &world).expect("protect plan");
    apply_plan(
        &plan,
        &plan.confirm(10, 60).expect("confirmation"),
        &mut world,
        20,
        "grace",
        &mut AuditLog::new(),
    )
    .expect("apply protect");

    let bytes = world.encode_state();
    let decoded = WorldSnapshot::decode_state(&bytes).expect("decode state");
    assert_eq!(decoded, world);
    assert!(decoded.arrays[0].protected);
    assert_eq!(decoded.digest(), world.digest());

    let mut corrupt = bytes.clone();
    let last = corrupt.len() - 1;
    corrupt[last] ^= 0x01;
    assert_eq!(
        WorldSnapshot::decode_state(&corrupt),
        Err(PlanError::CorruptState)
    );
    assert_eq!(
        WorldSnapshot::decode_state(&bytes[..bytes.len() - 1]),
        Err(PlanError::CorruptState)
    );
    let mut extended = bytes.clone();
    extended.push(0);
    assert_eq!(
        WorldSnapshot::decode_state(&extended),
        Err(PlanError::CorruptState)
    );
}

#[test]
fn mirror_member_removal_is_protected_and_limited_to_raid1() {
    let raid1 = Geometry::new(RaidLevel::Raid1, 4, 2).expect("raid1");
    let mut world = created_custom_world(raid1, uuid(120), &[1, 2, 3, 4]);
    let remove = PlanRequest::RemoveMember {
        array_uuid: uuid(120),
        member: identity(1),
    };

    // Protect, confirm refusal, then unlock with a separate reviewed plan.
    let protect = PlanRequest::SetProtection {
        array_uuid: uuid(120),
        protected: true,
    };
    let protect_plan = Plan::generate(&protect, &world).expect("protect plan");
    apply_plan(
        &protect_plan,
        &protect_plan.confirm(10, 60).expect("confirmation"),
        &mut world,
        20,
        "henry",
        &mut AuditLog::new(),
    )
    .expect("protect");
    assert_eq!(
        Plan::generate(&remove, &world),
        Err(PlanError::ArrayProtected)
    );
    let unlock = PlanRequest::SetProtection {
        array_uuid: uuid(120),
        protected: false,
    };
    let unlock_plan = Plan::generate(&unlock, &world).expect("unlock plan");
    apply_plan(
        &unlock_plan,
        &unlock_plan.confirm(30, 60).expect("confirmation"),
        &mut world,
        40,
        "henry",
        &mut AuditLog::new(),
    )
    .expect("unlock");

    // Removing a present mirror member rewrites remaining metadata, clears
    // the removed member's metadata, and leaves the data area untouched.
    let plan = Plan::generate(&remove, &world).expect("remove plan");
    assert_eq!(plan.observations.len(), 4);
    assert_eq!(plan.affected_ranges.len(), 8);
    assert!(plan.affected_ranges.iter().all(|range| {
        range.area == AffectedArea::Metadata
            && ((range.start_block, range.block_count) == (0, 16)
                || (range.start_block, range.block_count) == (1008, 16))
    }));
    assert_eq!(
        plan.warnings,
        vec![
            PlanWarning::MemberWillBeRemoved,
            PlanWarning::MirrorDepthReduced,
            PlanWarning::MemberMetadataWillBeCleared,
        ]
    );
    let mut audit = AuditLog::new();
    apply_plan(
        &plan,
        &plan.confirm(50, 60).expect("confirmation"),
        &mut world,
        60,
        "henry",
        &mut audit,
    )
    .expect("remove");
    let array = &world.arrays[0];
    assert_eq!(array.members.len(), 3);
    assert_eq!(
        array.geometry,
        Geometry::new(RaidLevel::Raid1, 3, 2).expect("geometry")
    );
    assert_eq!(array.phase, ArrayPhase::Clean);
    assert_eq!(array.generation, 2);
    assert!(array.members.iter().all(|m| m.generation == 2));
    assert!(array.members.iter().all(|m| m.member_uuid != uuid(1)));
    assert_eq!(world.unassigned_members.len(), 1);
    assert_eq!(world.unassigned_members[0].member_uuid, uuid(1));
    assert_eq!(world.unassigned_members[0].generation, 0);
    assert_eq!(audit.entries().len(), 1);
    assert_eq!(
        audit.entries()[0].operation,
        PlanOperation::RemoveMember {
            array_uuid: uuid(120),
            member: identity(1),
        }
    );
    // Replay is stale after the world revision bump.
    assert_eq!(
        apply_plan(
            &plan,
            &plan.confirm(50, 60).expect("confirmation"),
            &mut world,
            61,
            "henry",
            &mut AuditLog::new(),
        ),
        Err(ApplyError::StaleState)
    );

    // Removing a missing member leaves the remaining three in sync and no
    // detached member to return to the unassigned pool.
    let mut degraded = created_custom_world(raid1, uuid(120), &[1, 2, 3, 4]);
    degraded.arrays[0].members[3].state = MemberState::Missing;
    degraded.arrays[0].phase = ArrayPhase::Degraded;
    let remove_missing = PlanRequest::RemoveMember {
        array_uuid: uuid(120),
        member: identity(4),
    };
    let plan = Plan::generate(&remove_missing, &degraded).expect("remove missing plan");
    assert_eq!(plan.affected_ranges.len(), 6);
    assert_eq!(
        plan.warnings,
        vec![
            PlanWarning::MemberWillBeRemoved,
            PlanWarning::MirrorDepthReduced,
        ]
    );
    let mut after = degraded.clone();
    apply_plan(
        &plan,
        &plan.confirm(10, 60).expect("confirmation"),
        &mut after,
        20,
        "henry",
        &mut AuditLog::new(),
    )
    .expect("remove missing");
    assert_eq!(after.arrays[0].members.len(), 3);
    assert_eq!(after.arrays[0].phase, ArrayPhase::Clean);
    assert!(after.unassigned_members.is_empty());

    // Another remaining missing member blocks removal.
    let mut still_degraded = created_custom_world(raid1, uuid(120), &[1, 2, 3, 4]);
    still_degraded.arrays[0].members[1].state = MemberState::Missing;
    still_degraded.arrays[0].phase = ArrayPhase::Degraded;
    assert_eq!(
        Plan::generate(
            &PlanRequest::RemoveMember {
                array_uuid: uuid(120),
                member: identity(1),
            },
            &still_degraded
        ),
        Err(PlanError::InvalidArrayState)
    );

    // Stale/Quarantined targets are refused.
    let mut stale = created_custom_world(raid1, uuid(120), &[1, 2, 3, 4]);
    stale.arrays[0].members[0].state = MemberState::Stale;
    assert_eq!(
        Plan::generate(&remove, &stale),
        Err(PlanError::InvalidArrayState)
    );
    // Unknown, invalid, and unsupported-level targets.
    assert_eq!(
        Plan::generate(
            &PlanRequest::RemoveMember {
                array_uuid: uuid(120),
                member: identity(99),
            },
            &created_custom_world(raid1, uuid(120), &[1, 2, 3, 4])
        ),
        Err(PlanError::MemberNotAvailable)
    );
    assert_eq!(
        Plan::generate(
            &PlanRequest::RemoveMember {
                array_uuid: uuid(120),
                member: MemberIdentity::new([0u8; 16], fingerprint(1)),
            },
            &world
        ),
        Err(PlanError::InvalidMemberIdentity)
    );
    // Removing from a two-member mirror would leave an invalid geometry.
    let two = created_custom_world(
        Geometry::new(RaidLevel::Raid1, 2, 2).expect("raid1"),
        uuid(121),
        &[1, 2],
    );
    assert_eq!(
        Plan::generate(
            &PlanRequest::RemoveMember {
                array_uuid: uuid(121),
                member: identity(1),
            },
            &two
        ),
        Err(PlanError::MemberRemovalUnsupported)
    );
    // Non-RAID1 arrays do not support member removal yet.
    assert_eq!(
        Plan::generate(
            &PlanRequest::RemoveMember {
                array_uuid: uuid(100),
                member: identity(1),
            },
            &created_world()
        ),
        Err(PlanError::MemberRemovalUnsupported)
    );
}
