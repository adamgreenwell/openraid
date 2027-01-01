use openraid_core::BLOCK_SIZE;
use openraid_jobs::{JobId, JobKind, JobManager, JobSpec, JobState, Throttle};
use openraid_maintenance::{
    LayoutError, MaintenanceDevice, MaintenanceError, MaintenanceKind, MaintenanceOutcome,
    maintenance_total_units, run_maintenance,
};
use openraid_sim::{CacheMode, Fault, SimDisk, SimError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MemoryError {
    Read,
    Write,
    Flush,
}

struct MemoryDevice {
    blocks: Vec<[u8; BLOCK_SIZE]>,
    flush_count: u32,
    fail_read: Option<u64>,
    fail_write: Option<u64>,
    fail_flush: bool,
    corrupt_reads: bool,
}

impl MemoryDevice {
    fn new(blocks: usize, fill: u8) -> Self {
        Self {
            blocks: vec![[fill; BLOCK_SIZE]; blocks],
            flush_count: 0,
            fail_read: None,
            fail_write: None,
            fail_flush: false,
            corrupt_reads: false,
        }
    }
}

impl MaintenanceDevice for MemoryDevice {
    type Error = MemoryError;

    fn block_count(&self) -> u64 {
        self.blocks.len() as u64
    }

    fn read_block(&mut self, block: u64, out: &mut [u8; BLOCK_SIZE]) -> Result<(), Self::Error> {
        if self.fail_read == Some(block) {
            return Err(MemoryError::Read);
        }
        let source = self
            .blocks
            .get(usize::try_from(block).map_err(|_| MemoryError::Read)?)
            .ok_or(MemoryError::Read)?;
        if self.corrupt_reads {
            out.fill(0xFF);
        } else {
            out.copy_from_slice(source);
        }
        Ok(())
    }

    fn write_block(&mut self, block: u64, data: &[u8; BLOCK_SIZE]) -> Result<(), Self::Error> {
        if self.fail_write == Some(block) {
            return Err(MemoryError::Write);
        }
        let target = self
            .blocks
            .get_mut(usize::try_from(block).map_err(|_| MemoryError::Write)?)
            .ok_or(MemoryError::Write)?;
        target.copy_from_slice(data);
        Ok(())
    }

    fn flush(&mut self) -> Result<(), Self::Error> {
        if self.fail_flush {
            return Err(MemoryError::Flush);
        }
        self.flush_count += 1;
        Ok(())
    }
}

fn start_job(manager: &mut JobManager, kind: MaintenanceKind, blocks: u64) -> JobId {
    let total = maintenance_total_units(kind, blocks).expect("layout");
    let spec = JobSpec {
        array_uuid: [1u8; 16],
        kind: kind.job_kind(),
        total_units: total,
        throttle: None,
    };
    let id = manager.create_job(spec, 0).expect("create job");
    manager.start_job(id, 0).expect("start job");
    id
}

#[test]
fn operation_kinds_are_distinct_and_never_secure_erase() {
    assert_eq!(MaintenanceKind::Certify.job_kind(), JobKind::Certify);
    assert_eq!(MaintenanceKind::Zero.job_kind(), JobKind::Zero);
    assert_eq!(MaintenanceKind::QuickZero.job_kind(), JobKind::QuickZero);
    for kind in [
        MaintenanceKind::Certify,
        MaintenanceKind::Zero,
        MaintenanceKind::QuickZero,
    ] {
        assert!(!kind.is_secure_erase());
        assert!(!kind.name().contains("secure"));
    }
}

#[test]
fn certify_writes_and_verifies_a_deterministic_pattern() {
    let mut device = MemoryDevice::new(3, 0xAA);
    let mut other = MemoryDevice::new(3, 0xAA);
    let mut manager = JobManager::new();
    let id = start_job(&mut manager, MaintenanceKind::Certify, 3);
    let mut tick = 0u64;
    let mut clock = || {
        tick += 1;
        tick
    };
    let outcome = run_maintenance(
        MaintenanceKind::Certify,
        &mut device,
        &mut manager,
        id,
        7,
        &mut clock,
    )
    .expect("certify");
    assert_eq!(
        outcome,
        MaintenanceOutcome::Completed { completed_units: 3 }
    );
    assert_eq!(device.flush_count, 1);
    assert_eq!(manager.job(id).expect("job").state(), &JobState::Completed);
    assert_eq!(manager.job(id).expect("job").completed_units(), 3);
    assert!(device.blocks.iter().all(|block| block[0] != 0xAA));
    assert_ne!(device.blocks[0], device.blocks[1]);
    assert_ne!(device.blocks[1], device.blocks[2]);
    assert!(
        manager
            .events()
            .iter()
            .any(|event| event.event == openraid_jobs::JobEventKind::Completed)
    );

    // Same seed and block index produce the same pattern; a different seed
    // produces different bytes.
    let mut manager_b = JobManager::new();
    let id_b = start_job(&mut manager_b, MaintenanceKind::Certify, 3);
    let mut tick_b = 0u64;
    let mut clock_b = || {
        tick_b += 1;
        tick_b
    };
    run_maintenance(
        MaintenanceKind::Certify,
        &mut other,
        &mut manager_b,
        id_b,
        7,
        &mut clock_b,
    )
    .expect("certify");
    assert_eq!(device.blocks, other.blocks);
    let mut third = MemoryDevice::new(3, 0);
    let mut manager_c = JobManager::new();
    let id_c = start_job(&mut manager_c, MaintenanceKind::Certify, 3);
    let mut clock_c = || 1;
    run_maintenance(
        MaintenanceKind::Certify,
        &mut third,
        &mut manager_c,
        id_c,
        8,
        &mut clock_c,
    )
    .expect("certify");
    assert_ne!(device.blocks[0], third.blocks[0]);
}

#[test]
fn certify_reports_mismatch_write_and_flush_errors_without_completing() {
    let mut manager = JobManager::new();

    let mut corrupt = MemoryDevice::new(2, 0);
    corrupt.corrupt_reads = true;
    let id = start_job(&mut manager, MaintenanceKind::Certify, 2);
    let mut clock = || 1;
    assert_eq!(
        run_maintenance(
            MaintenanceKind::Certify,
            &mut corrupt,
            &mut manager,
            id,
            7,
            &mut clock,
        ),
        Err(MaintenanceError::PatternMismatch { block: 0 })
    );
    assert_eq!(manager.job(id).expect("job").state(), &JobState::Running);
    assert_eq!(corrupt.flush_count, 0);
    manager
        .fail_job(id, "pattern mismatch", 1)
        .expect("fail corrupt job");

    let mut write_fail = MemoryDevice::new(3, 0);
    write_fail.fail_write = Some(1);
    let id = start_job(&mut manager, MaintenanceKind::Certify, 3);
    assert_eq!(
        run_maintenance(
            MaintenanceKind::Certify,
            &mut write_fail,
            &mut manager,
            id,
            7,
            &mut clock,
        ),
        Err(MaintenanceError::Device(MemoryError::Write))
    );
    assert_eq!(manager.job(id).expect("job").completed_units(), 1);
    assert_eq!(write_fail.flush_count, 0);
    manager
        .fail_job(id, "write error", 1)
        .expect("fail write job");

    let mut flush_fail = MemoryDevice::new(2, 0);
    flush_fail.fail_flush = true;
    let id = start_job(&mut manager, MaintenanceKind::Certify, 2);
    assert_eq!(
        run_maintenance(
            MaintenanceKind::Certify,
            &mut flush_fail,
            &mut manager,
            id,
            7,
            &mut clock,
        ),
        Err(MaintenanceError::Device(MemoryError::Flush))
    );
    assert_eq!(manager.job(id).expect("job").state(), &JobState::Running);
}

#[test]
fn zero_overwrites_every_block_and_quick_zero_only_metadata() {
    let mut manager = JobManager::new();
    let mut clock = || 1u64;

    let mut device = MemoryDevice::new(4, 0xAA);
    let id = start_job(&mut manager, MaintenanceKind::Zero, 4);
    let outcome = run_maintenance(
        MaintenanceKind::Zero,
        &mut device,
        &mut manager,
        id,
        0,
        &mut clock,
    )
    .expect("zero");
    assert_eq!(
        outcome,
        MaintenanceOutcome::Completed { completed_units: 4 }
    );
    assert!(
        device
            .blocks
            .iter()
            .all(|block| block.iter().all(|b| *b == 0))
    );
    assert_eq!(device.flush_count, 1);
    assert_eq!(manager.job(id).expect("job").state(), &JobState::Completed);

    let mut quick = MemoryDevice::new(64, 0xAA);
    let id = start_job(&mut manager, MaintenanceKind::QuickZero, 64);
    let outcome = run_maintenance(
        MaintenanceKind::QuickZero,
        &mut quick,
        &mut manager,
        id,
        0,
        &mut clock,
    )
    .expect("quick zero");
    assert_eq!(
        outcome,
        MaintenanceOutcome::Completed {
            completed_units: 32
        }
    );
    assert!(
        quick.blocks[..16]
            .iter()
            .all(|block| block.iter().all(|b| *b == 0))
    );
    assert!(
        quick.blocks[16..48]
            .iter()
            .all(|block| block.iter().all(|b| *b == 0xAA))
    );
    assert!(
        quick.blocks[48..]
            .iter()
            .all(|block| block.iter().all(|b| *b == 0))
    );
    assert_eq!(quick.flush_count, 1);
    assert_eq!(
        maintenance_total_units(MaintenanceKind::QuickZero, 64),
        Ok(32)
    );
    assert_eq!(
        maintenance_total_units(MaintenanceKind::QuickZero, 63),
        Err(LayoutError::DeviceTooSmall {
            blocks: 63,
            required: 64
        })
    );
}

#[test]
fn zero_mismatch_is_reported_without_completing() {
    let mut manager = JobManager::new();
    let mut device = MemoryDevice::new(2, 0xAA);
    device.corrupt_reads = true;
    let id = start_job(&mut manager, MaintenanceKind::Zero, 2);
    let mut clock = || 1u64;
    assert_eq!(
        run_maintenance(
            MaintenanceKind::Zero,
            &mut device,
            &mut manager,
            id,
            0,
            &mut clock,
        ),
        Err(MaintenanceError::ZeroMismatch { block: 0 })
    );
    assert_eq!(device.flush_count, 0);
    assert_eq!(manager.job(id).expect("job").state(), &JobState::Running);
}

#[test]
fn pause_resume_cancel_and_resume_from_progress() {
    let mut manager = JobManager::new();
    let mut clock = || 1u64;
    let mut device = MemoryDevice::new(4, 0);

    let id = start_job(&mut manager, MaintenanceKind::Certify, 4);
    manager.pause_job(id, 1).expect("pause");
    assert_eq!(
        run_maintenance(
            MaintenanceKind::Certify,
            &mut device,
            &mut manager,
            id,
            7,
            &mut clock,
        ),
        Ok(MaintenanceOutcome::Paused { completed_units: 0 })
    );
    assert!(
        device
            .blocks
            .iter()
            .all(|block| *block == [0u8; BLOCK_SIZE])
    );
    manager.resume_job(id, 2).expect("resume");
    assert_eq!(
        run_maintenance(
            MaintenanceKind::Certify,
            &mut device,
            &mut manager,
            id,
            7,
            &mut clock,
        ),
        Ok(MaintenanceOutcome::Completed { completed_units: 4 })
    );

    // Cancel before the run starts.
    let mut cancelled_device = MemoryDevice::new(2, 0);
    let cancelled = start_job(&mut manager, MaintenanceKind::Zero, 2);
    manager.cancel_job(cancelled, 3).expect("cancel");
    assert_eq!(
        run_maintenance(
            MaintenanceKind::Zero,
            &mut cancelled_device,
            &mut manager,
            cancelled,
            0,
            &mut clock,
        ),
        Ok(MaintenanceOutcome::Cancelled { completed_units: 0 })
    );
    assert!(
        cancelled_device
            .blocks
            .iter()
            .all(|block| *block == [0u8; BLOCK_SIZE])
    );

    // Resume from an already reported progress point.
    let mut partial_device = MemoryDevice::new(4, 0x55);
    let partial = start_job(&mut manager, MaintenanceKind::Certify, 4);
    manager.report_progress(partial, 2, 4).expect("advance");
    assert_eq!(
        run_maintenance(
            MaintenanceKind::Certify,
            &mut partial_device,
            &mut manager,
            partial,
            7,
            &mut clock,
        ),
        Ok(MaintenanceOutcome::Completed { completed_units: 4 })
    );
    assert!(
        partial_device.blocks[..2]
            .iter()
            .all(|block| *block == [0x55; BLOCK_SIZE])
    );
    assert!(
        partial_device.blocks[2..]
            .iter()
            .all(|block| *block != [0x55; BLOCK_SIZE])
    );

    // Throttled jobs are rejected by the runner.
    let spec = JobSpec {
        array_uuid: [2u8; 16],
        kind: JobKind::Zero,
        total_units: 2,
        throttle: Some(Throttle {
            units_per_second: 1,
            burst_units: 1,
        }),
    };
    let throttled = manager.create_job(spec, 0).expect("create");
    manager.start_job(throttled, 0).expect("start");
    let mut throttled_device = MemoryDevice::new(2, 0);
    assert_eq!(
        run_maintenance(
            MaintenanceKind::Zero,
            &mut throttled_device,
            &mut manager,
            throttled,
            0,
            &mut clock,
        ),
        Err(MaintenanceError::ThrottleUnsupported)
    );
    assert!(
        throttled_device
            .blocks
            .iter()
            .all(|block| *block == [0u8; BLOCK_SIZE])
    );
}

#[test]
fn job_kind_and_total_must_match_the_operation() {
    let mut manager = JobManager::new();
    let mut clock = || 1u64;
    let mut device = MemoryDevice::new(2, 0);
    let wrong_kind = start_job(&mut manager, MaintenanceKind::Zero, 2);
    assert_eq!(
        run_maintenance(
            MaintenanceKind::Certify,
            &mut device,
            &mut manager,
            wrong_kind,
            0,
            &mut clock,
        ),
        Err(MaintenanceError::JobKindMismatch {
            expected: JobKind::Certify,
            actual: JobKind::Zero
        })
    );
    let spec = JobSpec {
        array_uuid: [3u8; 16],
        kind: JobKind::Certify,
        total_units: 1,
        throttle: None,
    };
    let wrong_total = manager.create_job(spec, 0).expect("create");
    manager.start_job(wrong_total, 0).expect("start");
    assert_eq!(
        run_maintenance(
            MaintenanceKind::Certify,
            &mut device,
            &mut manager,
            wrong_total,
            0,
            &mut clock,
        ),
        Err(MaintenanceError::JobTotalMismatch {
            expected: 2,
            actual: 1
        })
    );
    assert_eq!(
        run_maintenance(
            MaintenanceKind::Certify,
            &mut device,
            &mut manager,
            JobId(99),
            0,
            &mut clock,
        ),
        Err(MaintenanceError::UnknownJob(JobId(99)))
    );
}

struct SimDevice<'a> {
    disk: &'a mut SimDisk,
}

impl MaintenanceDevice for SimDevice<'_> {
    type Error = SimError;

    fn block_count(&self) -> u64 {
        self.disk.block_count() as u64
    }

    fn read_block(&mut self, block: u64, out: &mut [u8; BLOCK_SIZE]) -> Result<(), Self::Error> {
        let offset = usize::try_from(block).map_err(|_| SimError::OutOfBounds)? * BLOCK_SIZE;
        let data = self.disk.read(offset, BLOCK_SIZE)?;
        if data.len() != BLOCK_SIZE {
            return Err(SimError::OutOfBounds);
        }
        out.copy_from_slice(&data);
        Ok(())
    }

    fn write_block(&mut self, block: u64, data: &[u8; BLOCK_SIZE]) -> Result<(), Self::Error> {
        let offset = usize::try_from(block).map_err(|_| SimError::OutOfBounds)? * BLOCK_SIZE;
        let written = self.disk.write(offset, data)?;
        if written != BLOCK_SIZE {
            return Err(SimError::WriteError);
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), Self::Error> {
        self.disk.flush()
    }
}

#[test]
fn maintenance_works_over_simulated_disks_and_reports_write_faults() {
    let mut manager = JobManager::new();
    let mut clock = || 1u64;

    let mut disk = SimDisk::new_memory(64, BLOCK_SIZE).expect("disk");
    disk.set_cache_mode(CacheMode::WriteThrough);
    for block in 0..64usize {
        disk.write(block * BLOCK_SIZE, &[0xAA; BLOCK_SIZE])
            .expect("seed");
    }
    let mut sim = SimDevice { disk: &mut disk };
    let id = start_job(&mut manager, MaintenanceKind::QuickZero, 64);
    assert_eq!(
        run_maintenance(
            MaintenanceKind::QuickZero,
            &mut sim,
            &mut manager,
            id,
            0,
            &mut clock,
        ),
        Ok(MaintenanceOutcome::Completed {
            completed_units: 32
        })
    );
    let zero = vec![0u8; BLOCK_SIZE];
    let pattern = vec![0xAAu8; BLOCK_SIZE];
    for block in 0..64usize {
        let data = sim.disk.read(block * BLOCK_SIZE, BLOCK_SIZE).expect("read");
        if !(16..48).contains(&block) {
            assert_eq!(data, zero, "block {block}");
        } else {
            assert_eq!(data, pattern, "block {block}");
        }
    }

    let mut disk = SimDisk::new_memory(3, BLOCK_SIZE).expect("disk");
    disk.set_cache_mode(CacheMode::WriteThrough);
    for block in 0..3usize {
        disk.write(block * BLOCK_SIZE, &[0xAA; BLOCK_SIZE])
            .expect("seed");
    }
    disk.schedule_write_fault(Fault::Error);
    let mut sim = SimDevice { disk: &mut disk };
    let id = start_job(&mut manager, MaintenanceKind::Zero, 3);
    assert_eq!(
        run_maintenance(
            MaintenanceKind::Zero,
            &mut sim,
            &mut manager,
            id,
            0,
            &mut clock,
        ),
        Err(MaintenanceError::Device(SimError::WriteError))
    );
    assert_eq!(manager.job(id).expect("job").completed_units(), 0);
}
