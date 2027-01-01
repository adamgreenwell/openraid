#![cfg(feature = "std")]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use openraid_jobs::{
    CheckpointStore, FileCheckpointStore, JobError, JobEventKind, JobKind, JobManager, JobSpec,
    JobState, Throttle,
};

static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "openraid-jobs-store-{}-{id}-{label}",
        std::process::id()
    ))
}

#[test]
fn file_store_persists_jobs_across_restart() {
    let directory = temp_dir("restart");
    let mut manager = JobManager::new();
    let mut spec = JobSpec {
        array_uuid: [1u8; 16],
        kind: JobKind::Rebuild,
        total_units: 100,
        throttle: Some(Throttle {
            units_per_second: 10,
            burst_units: 30,
        }),
    };
    let running = manager.create_job(spec, 0).expect("create running");
    manager.start_job(running, 0).expect("start");
    manager.report_progress(running, 25, 0).expect("progress");
    manager.pause_job(running, 5).expect("pause");
    spec.array_uuid = [2u8; 16];
    spec.kind = JobKind::Scrub;
    spec.total_units = 20;
    spec.throttle = None;
    let queued = manager.create_job(spec, 0).expect("create queued");

    let mut store = FileCheckpointStore::open(&directory).expect("open store");
    manager.save_all(&mut store).expect("save all");
    assert_eq!(fs::read_dir(&directory).expect("read dir").count(), 2);
    drop(manager);

    let mut reopened = FileCheckpointStore::open(&directory).expect("reopen store");
    let mut restored = JobManager::restore(&mut reopened).expect("restore");
    assert_eq!(restored.jobs().len(), 2);
    let job = restored.job(running).expect("running job");
    assert_eq!(job.state(), &JobState::Paused);
    assert_eq!(job.completed_units(), 25);
    assert_eq!(job.available_tokens(), 5);
    assert_eq!(
        restored.job(queued).expect("queued").state(),
        &JobState::Queued
    );
    assert!(
        restored
            .events()
            .iter()
            .any(|event| event.event == JobEventKind::Restored { paused: false })
    );

    // Continue after restore, save again to the same directory, and restore
    // the updated state.
    restored.resume_job(running, 1_000).expect("resume");
    restored
        .report_progress(running, 30, 1_000)
        .expect("progress");
    let mut store = FileCheckpointStore::open(&directory).expect("open store");
    restored.save_all(&mut store).expect("save resumed");
    let mut reopened = FileCheckpointStore::open(&directory).expect("reopen store");
    let restored_again = JobManager::restore(&mut reopened).expect("restore again");
    assert_eq!(
        restored_again
            .job(running)
            .expect("running job")
            .completed_units(),
        30
    );
    assert_eq!(
        restored_again.job(running).expect("job").state(),
        &JobState::Paused
    );
    assert_eq!(
        restored_again.job(queued).expect("job").state(),
        &JobState::Queued
    );
    let _ = fs::remove_dir_all(&directory);
}

#[test]
fn file_store_rejects_corrupt_checkpoints_and_bad_paths() {
    let directory = temp_dir("corrupt");
    let mut manager = JobManager::new();
    let id = manager
        .create_job(
            JobSpec {
                array_uuid: [3u8; 16],
                kind: JobKind::Certify,
                total_units: 4,
                throttle: None,
            },
            0,
        )
        .expect("create");
    manager.start_job(id, 0).expect("start");
    let mut store = FileCheckpointStore::open(&directory).expect("open");
    manager.save_checkpoint(id, &mut store).expect("save");
    let path = fs::read_dir(&directory)
        .expect("read dir")
        .next()
        .expect("entry")
        .expect("entry")
        .path();
    let mut bytes = fs::read(&path).expect("read checkpoint");
    bytes[10] ^= 0xFF;
    fs::write(&path, bytes).expect("write corrupt");
    let mut reopen = FileCheckpointStore::open(&directory).expect("reopen");
    assert_eq!(
        JobManager::restore(&mut reopen),
        Err(JobError::CheckpointError)
    );
    let _ = fs::remove_dir_all(&directory);

    // Opening a store where a regular file already exists must fail.
    let file_path = temp_dir("not-a-directory");
    fs::write(&file_path, b"x").expect("write file");
    assert!(FileCheckpointStore::open(&file_path).is_err());
    let _ = fs::remove_file(&file_path);
}

#[test]
fn file_store_ignores_non_checkpoint_files_and_rewrites_same_job() {
    let directory = temp_dir("rewrite");
    let mut store = FileCheckpointStore::open(&directory).expect("open");
    fs::write(directory.join("notes.txt"), b"ignore me").expect("write stray");
    let mut manager = JobManager::new();
    let id = manager
        .create_job(
            JobSpec {
                array_uuid: [4u8; 16],
                kind: JobKind::Zero,
                total_units: 10,
                throttle: None,
            },
            0,
        )
        .expect("create");
    manager.start_job(id, 0).expect("start");
    manager.save_checkpoint(id, &mut store).expect("save one");
    manager.report_progress(id, 4, 1).expect("progress");
    manager.save_checkpoint(id, &mut store).expect("save two");
    assert_eq!(
        fs::read_dir(&directory)
            .expect("read dir")
            .filter(|entry| entry
                .as_ref()
                .map(|entry| entry.path().extension().and_then(|ext| ext.to_str()) == Some("chk"))
                .unwrap_or(false))
            .count(),
        1
    );
    let checkpoints = store.load_all().expect("load");
    assert_eq!(checkpoints.len(), 1);
    assert_eq!(checkpoints[0].job_id, id);
    assert_eq!(checkpoints[0].completed_units, 4);
    assert_eq!(checkpoints[0].state, JobState::Running);
    let _ = fs::remove_dir_all(&directory);
}
