//! Destructive maintenance jobs over a block-device trait.
//!
//! The three operations are deliberately distinct:
//!
//! * **Certify** writes a deterministic pattern to every block, reads each
//!   block back to verify it, and flushes. It destroys data and is not a
//!   secure erase.
//! * **Zero** writes zeros to every block, verifies the write path by reading
//!   each block back, and flushes. It is not a secure erase.
//! * **QuickZero** zeros only the ODF head and tail reserved metadata regions,
//!   verifies them, and flushes. Data area blocks are untouched. It is not a
//!   secure erase.
//!
//! Progress is reported through `openraid-jobs`. The caller creates and starts
//! the matching job; the runner pauses or cancels when the job manager says the
//! job is paused or cancelled. Throttling is left to the adapter scheduler.

#![no_std]

use openraid_core::{BLOCK_SIZE, HEAD_RESERVED_BLOCKS, MIN_MEMBER_BLOCKS, TAIL_RESERVED_BLOCKS};
use openraid_jobs::{JobError, JobId, JobKind, JobManager, JobState};

/// Block-device operations needed by maintenance jobs.
pub trait MaintenanceDevice {
    type Error;

    /// Total number of 4096-byte blocks on the device.
    fn block_count(&self) -> u64;
    fn read_block(&mut self, block: u64, out: &mut [u8; BLOCK_SIZE]) -> Result<(), Self::Error>;
    fn write_block(&mut self, block: u64, data: &[u8; BLOCK_SIZE]) -> Result<(), Self::Error>;
    fn flush(&mut self) -> Result<(), Self::Error>;
}

/// Distinct destructive maintenance operation. None of these is a secure
/// erase, and the API never describes them as one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaintenanceKind {
    Certify,
    Zero,
    QuickZero,
}

impl MaintenanceKind {
    pub const fn job_kind(self) -> JobKind {
        match self {
            Self::Certify => JobKind::Certify,
            Self::Zero => JobKind::Zero,
            Self::QuickZero => JobKind::QuickZero,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Certify => "certify",
            Self::Zero => "zero",
            Self::QuickZero => "quick-zero",
        }
    }

    /// Always false: certify, zero, and quick-zero are overwrite/verification
    /// operations, not secure erasure.
    pub const fn is_secure_erase(self) -> bool {
        false
    }
}

/// Layout validation failure before any device write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutError {
    DeviceTooSmall { blocks: u64, required: u64 },
}

/// Number of progress units for a maintenance operation. For certify and zero
/// this is every block; for quick-zero it is the 32 reserved metadata blocks.
pub fn maintenance_total_units(
    kind: MaintenanceKind,
    device_blocks: u64,
) -> Result<u64, LayoutError> {
    match kind {
        MaintenanceKind::Certify | MaintenanceKind::Zero => {
            if device_blocks == 0 {
                Err(LayoutError::DeviceTooSmall {
                    blocks: 0,
                    required: 1,
                })
            } else {
                Ok(device_blocks)
            }
        }
        MaintenanceKind::QuickZero => {
            if device_blocks < MIN_MEMBER_BLOCKS {
                Err(LayoutError::DeviceTooSmall {
                    blocks: device_blocks,
                    required: MIN_MEMBER_BLOCKS,
                })
            } else {
                Ok(HEAD_RESERVED_BLOCKS + TAIL_RESERVED_BLOCKS)
            }
        }
    }
}

fn target_block(kind: MaintenanceKind, device_blocks: u64, index: u64) -> u64 {
    match kind {
        MaintenanceKind::QuickZero if index >= HEAD_RESERVED_BLOCKS => {
            device_blocks - TAIL_RESERVED_BLOCKS + (index - HEAD_RESERVED_BLOCKS)
        }
        _ => index,
    }
}

/// Errors from a maintenance run. Device errors are passed through unchanged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MaintenanceError<E> {
    Layout(LayoutError),
    UnknownJob(JobId),
    JobKindMismatch { expected: JobKind, actual: JobKind },
    JobTotalMismatch { expected: u64, actual: u64 },
    ThrottleUnsupported,
    JobNotRunning(JobState),
    Device(E),
    PatternMismatch { block: u64 },
    ZeroMismatch { block: u64 },
    Job(JobError),
}

/// Result of a run that stopped without an error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaintenanceOutcome {
    Completed { completed_units: u64 },
    Paused { completed_units: u64 },
    Cancelled { completed_units: u64 },
}

fn pattern_block(block: u64, seed: u64) -> [u8; BLOCK_SIZE] {
    let mut state = seed ^ block.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let mut output = [0u8; BLOCK_SIZE];
    for chunk in output.chunks_mut(8) {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut value = state;
        value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        value ^= value >> 31;
        chunk.copy_from_slice(&value.to_le_bytes());
    }
    output
}

/// Run one maintenance operation.
///
/// The caller must have created a job with the matching `JobKind` and
/// `maintenance_total_units(kind, device.block_count())` units, and started
/// it. The runner reads the job's current `completed_units` and continues from
/// there, so pausing, persisting a checkpoint, and resuming are supported by
/// resuming the job and calling this function again.
///
/// Throttled jobs are rejected with `ThrottleUnsupported`; rate limiting is the
/// adapter's responsibility. A job paused or cancelled during a run returns
/// the corresponding outcome without treating it as an error.
pub fn run_maintenance<D: MaintenanceDevice, C: FnMut() -> u64>(
    kind: MaintenanceKind,
    device: &mut D,
    jobs: &mut JobManager,
    job_id: JobId,
    seed: u64,
    now_ms: &mut C,
) -> Result<MaintenanceOutcome, MaintenanceError<D::Error>> {
    let device_blocks = device.block_count();
    let total_units =
        maintenance_total_units(kind, device_blocks).map_err(MaintenanceError::Layout)?;
    let expected_kind = kind.job_kind();
    let job = jobs
        .job(job_id)
        .ok_or(MaintenanceError::UnknownJob(job_id))?;
    if job.kind() != expected_kind {
        return Err(MaintenanceError::JobKindMismatch {
            expected: expected_kind,
            actual: job.kind(),
        });
    }
    if job.total_units() != total_units {
        return Err(MaintenanceError::JobTotalMismatch {
            expected: total_units,
            actual: job.total_units(),
        });
    }
    if job.throttle().is_some() {
        return Err(MaintenanceError::ThrottleUnsupported);
    }
    let mut completed = job.completed_units();
    if completed > total_units {
        return Err(MaintenanceError::JobTotalMismatch {
            expected: total_units,
            actual: completed,
        });
    }
    match job.state() {
        JobState::Paused => {
            return Ok(MaintenanceOutcome::Paused {
                completed_units: completed,
            });
        }
        JobState::Cancelled => {
            return Ok(MaintenanceOutcome::Cancelled {
                completed_units: completed,
            });
        }
        JobState::Completed => {
            return Ok(MaintenanceOutcome::Completed {
                completed_units: job.completed_units(),
            });
        }
        JobState::Running => {}
        other => return Err(MaintenanceError::JobNotRunning(other.clone())),
    }

    while completed < total_units {
        let job = jobs
            .job(job_id)
            .ok_or(MaintenanceError::UnknownJob(job_id))?;
        match job.state() {
            JobState::Running => {}
            JobState::Paused => {
                return Ok(MaintenanceOutcome::Paused {
                    completed_units: completed,
                });
            }
            JobState::Cancelled => {
                return Ok(MaintenanceOutcome::Cancelled {
                    completed_units: completed,
                });
            }
            other => return Err(MaintenanceError::JobNotRunning(other.clone())),
        }
        let block = target_block(kind, device_blocks, completed);
        let mut readback = [0u8; BLOCK_SIZE];
        match kind {
            MaintenanceKind::Certify => {
                let pattern = pattern_block(block, seed);
                device
                    .write_block(block, &pattern)
                    .map_err(MaintenanceError::Device)?;
                device
                    .read_block(block, &mut readback)
                    .map_err(MaintenanceError::Device)?;
                if readback != pattern {
                    return Err(MaintenanceError::PatternMismatch { block });
                }
            }
            MaintenanceKind::Zero | MaintenanceKind::QuickZero => {
                let zeros = [0u8; BLOCK_SIZE];
                device
                    .write_block(block, &zeros)
                    .map_err(MaintenanceError::Device)?;
                device
                    .read_block(block, &mut readback)
                    .map_err(MaintenanceError::Device)?;
                if readback.iter().any(|byte| *byte != 0) {
                    return Err(MaintenanceError::ZeroMismatch { block });
                }
            }
        }
        completed += 1;
        if completed < total_units {
            jobs.report_progress(job_id, completed, now_ms())
                .map_err(MaintenanceError::Job)?;
        }
    }

    // Final flush is part of completion semantics. Progress reaches the total
    // only after the flush succeeds.
    device.flush().map_err(MaintenanceError::Device)?;
    jobs.report_progress(job_id, total_units, now_ms())
        .map_err(MaintenanceError::Job)?;
    Ok(MaintenanceOutcome::Completed {
        completed_units: total_units,
    })
}
