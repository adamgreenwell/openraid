use openraid_jobs::{
    CheckpointStore, JobCheckpoint, JobError, JobEventKind, JobId, JobKind, JobManager, JobSpec,
    JobState, MemoryCheckpointStore, Throttle,
};

fn array(value: u8) -> [u8; 16] {
    let mut bytes = [0u8; 16];
    bytes[0] = value;
    bytes[15] = value;
    bytes
}

fn spec(array_value: u8, kind: JobKind, total_units: u64) -> JobSpec {
    JobSpec {
        array_uuid: array(array_value),
        kind,
        total_units,
        throttle: None,
    }
}

#[test]
fn job_lifecycle_progress_and_events() {
    let mut manager = JobManager::new();
    let id = manager
        .create_job(spec(1, JobKind::Scrub, 10), 0)
        .expect("create");
    assert_eq!(id, JobId(1));
    let job = manager.job(id).expect("job");
    assert_eq!(job.state(), &JobState::Queued);
    assert_eq!(job.completed_units(), 0);
    assert_eq!(job.total_units(), 10);
    assert_eq!(job.kind(), JobKind::Scrub);
    assert_eq!(job.array_uuid(), array(1));
    assert_eq!(job.created_at_ms(), 0);

    manager.start_job(id, 10).expect("start");
    assert_eq!(manager.job(id).expect("job").state(), &JobState::Running);
    manager.report_progress(id, 4, 20).expect("progress");
    assert_eq!(manager.job(id).expect("job").completed_units(), 4);
    manager.report_progress(id, 10, 30).expect("complete");
    let job = manager.job(id).expect("job");
    assert_eq!(job.state(), &JobState::Completed);
    assert_eq!(job.completed_units(), 10);
    assert_eq!(job.last_update_ms(), 30);

    let kinds: Vec<&JobEventKind> = manager.events().iter().map(|event| &event.event).collect();
    assert_eq!(
        kinds,
        vec![
            &JobEventKind::Created,
            &JobEventKind::Started,
            &JobEventKind::Progress {
                completed_units: 4,
                total_units: 10
            },
            &JobEventKind::Progress {
                completed_units: 10,
                total_units: 10
            },
            &JobEventKind::Completed,
        ]
    );
    let sequences: Vec<u64> = manager
        .events()
        .iter()
        .map(|event| event.sequence)
        .collect();
    assert_eq!(sequences, vec![1, 2, 3, 4, 5]);
    assert_eq!(manager.events_since(2).count(), 3);
    assert_eq!(manager.events_since(5).count(), 0);
    assert_eq!(manager.events()[2].timestamp_ms, 20);

    // Terminal jobs reject all further transitions.
    assert!(matches!(
        manager.start_job(id, 40),
        Err(JobError::InvalidState { .. })
    ));
    assert!(matches!(
        manager.report_progress(id, 10, 40),
        Err(JobError::InvalidState { .. })
    ));
    assert!(matches!(
        manager.pause_job(id, 40),
        Err(JobError::InvalidState { .. })
    ));
    assert!(matches!(
        manager.cancel_job(id, 40),
        Err(JobError::InvalidState { .. })
    ));
    assert!(matches!(
        manager.fail_job(id, "late", 40),
        Err(JobError::InvalidState { .. })
    ));
    assert_eq!(
        manager.start_job(JobId(99), 40),
        Err(JobError::UnknownJob(JobId(99)))
    );
    assert!(manager.job(JobId(99)).is_none());
    assert_eq!(manager.jobs().len(), 1);
}

#[test]
fn one_active_job_per_array_and_terminal_release() {
    let mut manager = JobManager::new();
    let first = manager
        .create_job(spec(1, JobKind::Scrub, 10), 0)
        .expect("first");
    assert_eq!(
        manager.create_job(spec(1, JobKind::Rebuild, 5), 0),
        Err(JobError::ConflictingJob { existing: first })
    );
    let other = manager
        .create_job(spec(2, JobKind::Scrub, 10), 0)
        .expect("other array");
    assert_eq!(other, JobId(2));
    manager.cancel_job(first, 1).expect("cancel");
    let replacement = manager
        .create_job(spec(1, JobKind::Rebuild, 5), 2)
        .expect("replacement");
    assert_eq!(replacement, JobId(3));

    assert_eq!(
        manager.create_job(spec(0, JobKind::Scrub, 10), 0),
        Err(JobError::ArrayUuidZero)
    );
    assert_eq!(
        manager.create_job(spec(3, JobKind::Scrub, 0), 0),
        Err(JobError::InvalidTotalUnits)
    );
    let mut bad_throttle = spec(4, JobKind::Scrub, 10);
    bad_throttle.throttle = Some(Throttle {
        units_per_second: 0,
        burst_units: 1,
    });
    assert_eq!(
        manager.create_job(bad_throttle, 0),
        Err(JobError::InvalidThrottle)
    );
}

#[test]
fn pause_resume_cancel_and_failure_transitions() {
    let mut manager = JobManager::new();
    let id = manager
        .create_job(spec(1, JobKind::Rebuild, 20), 0)
        .expect("create");
    manager.start_job(id, 0).expect("start");
    manager.report_progress(id, 3, 10).expect("progress");
    manager.pause_job(id, 20).expect("pause");
    assert_eq!(manager.job(id).expect("job").state(), &JobState::Paused);
    assert!(matches!(
        manager.report_progress(id, 4, 30),
        Err(JobError::InvalidState { .. })
    ));
    assert!(matches!(
        manager.start_job(id, 30),
        Err(JobError::InvalidState { .. })
    ));
    manager.resume_job(id, 30).expect("resume");
    manager.report_progress(id, 8, 40).expect("progress");
    manager.pause_job(id, 50).expect("pause");
    manager.cancel_job(id, 60).expect("cancel");
    assert_eq!(manager.job(id).expect("job").state(), &JobState::Cancelled);
    assert!(matches!(
        manager.resume_job(id, 70),
        Err(JobError::InvalidState { .. })
    ));
    assert!(matches!(
        manager.cancel_job(id, 70),
        Err(JobError::InvalidState { .. })
    ));
    assert_eq!(manager.job(id).expect("job").completed_units(), 8);

    let queued = manager
        .create_job(spec(2, JobKind::Zero, 4), 0)
        .expect("queued");
    manager.cancel_job(queued, 1).expect("cancel queued");
    assert!(matches!(
        manager.start_job(queued, 2),
        Err(JobError::InvalidState { .. })
    ));

    let failing = manager
        .create_job(spec(3, JobKind::Certify, 4), 0)
        .expect("failing");
    manager.start_job(failing, 0).expect("start");
    manager
        .fail_job(failing, "device vanished", 5)
        .expect("fail");
    assert_eq!(
        manager.job(failing).expect("job").state(),
        &JobState::Failed(String::from("device vanished"))
    );
    assert!(matches!(
        manager.fail_job(failing, "again", 6),
        Err(JobError::InvalidState { .. })
    ));
    let kinds: Vec<&JobEventKind> = manager.events().iter().map(|event| &event.event).collect();
    assert!(kinds.contains(&&JobEventKind::Paused));
    assert!(kinds.contains(&&JobEventKind::Resumed));
    assert!(kinds.contains(&&JobEventKind::Cancelled));
    assert!(kinds.iter().any(|event| matches!(
        event,
        JobEventKind::Failed { reason } if reason == "device vanished"
    )));
}

#[test]
fn token_bucket_throttling_is_deterministic() {
    let mut manager = JobManager::new();
    let mut throttled = spec(1, JobKind::Rebuild, 100);
    throttled.throttle = Some(Throttle {
        units_per_second: 10,
        burst_units: 10,
    });
    let id = manager.create_job(throttled, 0).expect("create");
    assert_eq!(manager.job(id).expect("job").available_tokens(), 10);
    manager.start_job(id, 0).expect("start");
    assert_eq!(manager.available_budget(id, 0).expect("budget"), 10);
    manager.report_progress(id, 10, 0).expect("burst");
    assert_eq!(manager.available_budget(id, 0).expect("budget"), 0);
    assert_eq!(
        manager.report_progress(id, 11, 0),
        Err(JobError::ThrottleExceeded {
            allowed: 0,
            requested: 1
        })
    );
    assert_eq!(manager.job(id).expect("job").completed_units(), 10);

    assert_eq!(manager.available_budget(id, 500).expect("budget"), 5);
    manager.report_progress(id, 15, 500).expect("half second");
    assert_eq!(manager.available_budget(id, 500).expect("budget"), 0);
    // A long idle period is capped by the burst size.
    assert_eq!(manager.available_budget(id, 100_000).expect("budget"), 10);
    manager
        .report_progress(id, 25, 100_000)
        .expect("burst again");
    assert_eq!(
        manager.report_progress(id, 20, 100_001),
        Err(JobError::ProgressBackwards {
            previous: 25,
            requested: 20
        })
    );
    assert_eq!(
        manager.report_progress(id, 101, 100_002),
        Err(JobError::ProgressOutOfRange {
            requested: 101,
            total: 100
        })
    );

    let mut unlimited = spec(2, JobKind::Scrub, 7);
    unlimited.throttle = None;
    let id = manager.create_job(unlimited, 0).expect("create");
    manager.start_job(id, 0).expect("start");
    assert_eq!(manager.available_budget(id, 0).expect("budget"), 7);
    manager.report_progress(id, 7, 0).expect("complete");
    assert_eq!(manager.job(id).expect("job").state(), &JobState::Completed);
    assert!(matches!(
        manager.available_budget(id, 1),
        Err(JobError::InvalidState { .. })
    ));
}

#[test]
fn checkpoints_encode_decode_and_validate_checksums() {
    let mut manager = JobManager::new();
    let mut throttled = spec(1, JobKind::Rebuild, 100);
    throttled.throttle = Some(Throttle {
        units_per_second: 20,
        burst_units: 10,
    });
    let id = manager.create_job(throttled, 0).expect("create");
    manager.start_job(id, 0).expect("start");
    manager.report_progress(id, 5, 0).expect("progress");
    manager.pause_job(id, 100).expect("pause");
    let mut store = MemoryCheckpointStore::new();
    manager.save_checkpoint(id, &mut store).expect("save");
    let checkpoint = store.entries()[0].clone();
    let encoded = checkpoint.encode();
    assert_eq!(JobCheckpoint::decode(&encoded), Ok(checkpoint.clone()));
    assert_eq!(checkpoint.job_id, id);
    assert_eq!(checkpoint.completed_units, 5);
    assert_eq!(checkpoint.state, JobState::Paused);

    let mut corrupt = encoded.clone();
    let last = corrupt.len() - 1;
    corrupt[last] ^= 0x01;
    assert_eq!(
        JobCheckpoint::decode(&corrupt),
        Err(JobError::CorruptCheckpoint)
    );
    assert_eq!(
        JobCheckpoint::decode(&encoded[..encoded.len() - 1]),
        Err(JobError::CorruptCheckpoint)
    );
    let mut bad_magic = encoded.clone();
    bad_magic[0] ^= 0xFF;
    let checksum_index = bad_magic.len() - 4;
    let checksum = openraid_core::crc32c(&bad_magic[..checksum_index]);
    bad_magic[checksum_index..].copy_from_slice(&checksum.to_le_bytes());
    assert_eq!(
        JobCheckpoint::decode(&bad_magic),
        Err(JobError::CorruptCheckpoint)
    );

    let failed = manager
        .create_job(spec(2, JobKind::Certify, 3), 0)
        .expect("create");
    manager.start_job(failed, 0).expect("start");
    manager.fail_job(failed, "boom", 7).expect("fail");
    let mut store = MemoryCheckpointStore::new();
    manager
        .save_checkpoint(failed, &mut store)
        .expect("save failed");
    let checkpoint = store.entries()[0].clone();
    assert_eq!(JobCheckpoint::decode(&checkpoint.encode()), Ok(checkpoint));
}

#[test]
fn checkpoints_survive_restart_and_running_jobs_resume_paused() {
    let mut manager = JobManager::new();
    let mut throttled = spec(1, JobKind::Rebuild, 100);
    throttled.throttle = Some(Throttle {
        units_per_second: 10,
        burst_units: 30,
    });
    let running = manager.create_job(throttled, 0).expect("create running");
    manager.start_job(running, 0).expect("start");
    manager.report_progress(running, 25, 0).expect("progress");
    let queued = manager
        .create_job(spec(2, JobKind::Scrub, 20), 0)
        .expect("create queued");
    let paused = manager
        .create_job(spec(3, JobKind::Zero, 30), 0)
        .expect("create paused");
    manager.start_job(paused, 0).expect("start paused");
    manager.pause_job(paused, 5).expect("pause");
    let completed = manager
        .create_job(spec(4, JobKind::Scrub, 4), 0)
        .expect("create completed");
    manager.start_job(completed, 0).expect("start completed");
    manager.report_progress(completed, 4, 0).expect("complete");
    let failed = manager
        .create_job(spec(5, JobKind::Certify, 4), 0)
        .expect("create failed");
    manager.start_job(failed, 0).expect("start failed");
    manager.fail_job(failed, "io error", 1).expect("fail");

    let mut store = MemoryCheckpointStore::new();
    manager.save_all(&mut store).expect("save all");
    assert_eq!(store.entries().len(), 5);
    drop(manager);

    let mut restored = JobManager::restore(&mut store).expect("restore");
    assert_eq!(restored.jobs().len(), 3);
    let job = restored.job(running).expect("restored running");
    assert_eq!(job.state(), &JobState::Paused);
    assert_eq!(job.completed_units(), 25);
    assert_eq!(job.available_tokens(), 5);
    assert_eq!(
        restored.job(queued).expect("queued").state(),
        &JobState::Queued
    );
    assert_eq!(
        restored.job(paused).expect("paused").state(),
        &JobState::Paused
    );
    assert!(restored.job(completed).is_none());
    assert!(restored.job(failed).is_none());
    assert!(restored.events().iter().any(|event| {
        event.job_id == running && event.event == JobEventKind::Restored { paused: true }
    }));
    assert!(restored.events().iter().any(|event| {
        event.job_id == queued && event.event == JobEventKind::Restored { paused: false }
    }));

    // A restored running job must be explicitly resumed before progress.
    assert!(matches!(
        restored.report_progress(running, 26, 1_000),
        Err(JobError::InvalidState { .. })
    ));
    restored
        .resume_job(running, 1_000)
        .expect("resume restored");
    assert_eq!(
        restored.available_budget(running, 1_000).expect("budget"),
        5
    );
    restored
        .report_progress(running, 30, 1_000)
        .expect("continue");
    assert_eq!(restored.job(running).expect("job").completed_units(), 30);

    // New jobs do not collide with restored ids.
    let next = restored
        .create_job(spec(6, JobKind::Scrub, 1), 2_000)
        .expect("create next");
    assert_eq!(next, JobId(6));
    // A restored active job still blocks the same array.
    assert_eq!(
        restored.create_job(spec(2, JobKind::Rebuild, 5), 2_000),
        Err(JobError::ConflictingJob { existing: queued })
    );
}

#[test]
fn restore_rejects_conflicting_and_malformed_checkpoints() {
    fn checkpoint(job: u64, array_value: u8, state: JobState) -> JobCheckpoint {
        JobCheckpoint {
            job_id: JobId(job),
            array_uuid: array(array_value),
            kind: JobKind::Scrub,
            total_units: 10,
            completed_units: 0,
            state,
            throttle: None,
            tokens: 0,
            last_refill_ms: 0,
            created_at_ms: 0,
            last_update_ms: 0,
        }
    }

    struct VecStore(Vec<JobCheckpoint>);
    impl CheckpointStore for VecStore {
        type Error = ();
        fn save(&mut self, checkpoint: &JobCheckpoint) -> Result<(), Self::Error> {
            self.0.push(checkpoint.clone());
            Ok(())
        }
        fn load_all(&mut self) -> Result<Vec<JobCheckpoint>, Self::Error> {
            Ok(self.0.clone())
        }
    }

    let mut conflicting = VecStore(vec![
        checkpoint(1, 1, JobState::Queued),
        checkpoint(2, 1, JobState::Paused),
    ]);
    assert_eq!(
        JobManager::restore(&mut conflicting),
        Err(JobError::ConflictingCheckpoints {
            array_uuid: array(1)
        })
    );
    // Terminal jobs for the same array do not conflict with an active job.
    let mut terminal_ok = VecStore(vec![
        checkpoint(1, 1, JobState::Completed),
        checkpoint(2, 1, JobState::Running),
        checkpoint(3, 1, JobState::Failed(String::from("x"))),
    ]);
    let restored = JobManager::restore(&mut terminal_ok).expect("restore");
    assert_eq!(restored.jobs().len(), 1);
    assert_eq!(
        restored.job(JobId(2)).expect("job").state(),
        &JobState::Paused
    );

    let mut duplicate_ids = VecStore(vec![
        checkpoint(1, 1, JobState::Queued),
        checkpoint(1, 2, JobState::Queued),
    ]);
    assert_eq!(
        JobManager::restore(&mut duplicate_ids),
        Err(JobError::CorruptCheckpoint)
    );

    let mut bad = checkpoint(1, 1, JobState::Queued);
    bad.completed_units = 11;
    let mut bad_store = VecStore(vec![bad]);
    assert_eq!(
        JobManager::restore(&mut bad_store),
        Err(JobError::CorruptCheckpoint)
    );

    struct ErrorStore;
    impl CheckpointStore for ErrorStore {
        type Error = ();
        fn save(&mut self, _checkpoint: &JobCheckpoint) -> Result<(), Self::Error> {
            Err(())
        }
        fn load_all(&mut self) -> Result<Vec<JobCheckpoint>, Self::Error> {
            Err(())
        }
    }
    assert_eq!(
        JobManager::restore(&mut ErrorStore),
        Err(JobError::CheckpointError)
    );
}

#[test]
fn job_quota_is_enforced() {
    let mut manager = JobManager::new();
    for index in 1..=openraid_jobs::MAX_JOBS as u64 {
        let mut bytes = [0u8; 16];
        bytes[..8].copy_from_slice(&index.to_be_bytes());
        bytes[8..].copy_from_slice(&index.to_be_bytes());
        manager
            .create_job(
                JobSpec {
                    array_uuid: bytes,
                    kind: JobKind::Scrub,
                    total_units: 1,
                    throttle: None,
                },
                0,
            )
            .expect("create within quota");
    }
    assert_eq!(manager.jobs().len(), openraid_jobs::MAX_JOBS);

    let overflow = openraid_jobs::MAX_JOBS as u64 + 1;
    let mut bytes = [0u8; 16];
    bytes[..8].copy_from_slice(&overflow.to_be_bytes());
    bytes[8..].copy_from_slice(&overflow.to_be_bytes());
    assert_eq!(
        manager.create_job(
            JobSpec {
                array_uuid: bytes,
                kind: JobKind::Scrub,
                total_units: 1,
                throttle: None,
            },
            0,
        ),
        Err(JobError::JobLimitReached)
    );
    assert_eq!(manager.jobs().len(), openraid_jobs::MAX_JOBS);
}

#[test]
fn event_history_is_bounded_and_sequence_numbers_remain_monotonic() {
    let mut manager = JobManager::new();
    let id = manager
        .create_job(spec(1, JobKind::Scrub, 5000), 0)
        .expect("create");
    manager.start_job(id, 1).expect("start");
    for completed in 1..=5000u64 {
        manager
            .report_progress(id, completed, completed + 1)
            .expect("progress");
    }

    let events = manager.events();
    assert_eq!(events.len(), openraid_jobs::MAX_EVENT_HISTORY);
    let total_events = 2 + 5000 + 1; // Created, Started, progress events, Completed
    let first_expected = total_events - openraid_jobs::MAX_EVENT_HISTORY as u64 + 1;
    assert_eq!(events.first().expect("first").sequence, first_expected);
    assert_eq!(events.last().expect("last").sequence, total_events);
    assert_eq!(
        manager.events_since(0).count(),
        openraid_jobs::MAX_EVENT_HISTORY
    );
    assert_eq!(manager.events_since(total_events).count(), 0);
}
