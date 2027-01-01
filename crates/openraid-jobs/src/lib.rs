//! Deterministic job state for long-running OpenRAID work.
//!
//! The manager owns progress, pause/resume/cancel, token-bucket throttling,
//! checksummed checkpoints, restart restoration, array-conflict prevention,
//! and an in-memory event stream. It does not perform I/O; a platform adapter
//! executes work units and reports progress.

#![no_std]

extern crate alloc;
#[cfg(feature = "std")]
extern crate std;

use alloc::string::String;
use alloc::vec::Vec;

use openraid_core::crc32c;

#[cfg(feature = "std")]
mod file_store;

#[cfg(feature = "std")]
pub use file_store::FileCheckpointStore;

pub type Uuid = [u8; 16];
/// All timestamps are caller-supplied milliseconds.
pub type TimestampMs = u64;

const CHECKPOINT_MAGIC: [u8; 8] = *b"ORJOB1\0\0";
const CHECKPOINT_VERSION: u8 = 1;

/// Maximum number of jobs retained by one [`JobManager`].
///
/// The manager has no job-deletion operation, so this is a hard quota. A
/// `create_job` call beyond the quota fails with [`JobError::JobLimitReached`]
/// rather than growing memory without bound.
pub const MAX_JOBS: usize = 1024;

/// Maximum number of job events retained in memory.
///
/// Events beyond this window are discarded oldest-first; sequence numbers keep
/// increasing so a reader can detect a gap. Consumers should page through
/// events instead of expecting the full history.
pub const MAX_EVENT_HISTORY: usize = 4096;

/// Identifier of one job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct JobId(pub u64);

/// Long-running operation kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobKind {
    Scrub,
    Rebuild,
    Certify,
    Zero,
    QuickZero,
}

impl JobKind {
    pub const fn code(self) -> u8 {
        match self {
            Self::Scrub => 1,
            Self::Rebuild => 2,
            Self::Certify => 3,
            Self::Zero => 4,
            Self::QuickZero => 5,
        }
    }

    pub const fn from_code(code: u8) -> Option<Self> {
        match code {
            1 => Some(Self::Scrub),
            2 => Some(Self::Rebuild),
            3 => Some(Self::Certify),
            4 => Some(Self::Zero),
            5 => Some(Self::QuickZero),
            _ => None,
        }
    }
}

/// Token-bucket rate limit for one job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Throttle {
    pub units_per_second: u64,
    pub burst_units: u64,
}

impl Throttle {
    fn is_valid(&self) -> bool {
        self.units_per_second > 0 && self.burst_units > 0
    }
}

/// Lifecycle state of a job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobState {
    Queued,
    Running,
    Paused,
    Cancelled,
    Completed,
    Failed(String),
}

impl JobState {
    pub fn is_terminal(&self) -> bool {
        matches!(self, Self::Cancelled | Self::Completed | Self::Failed(_))
    }

    fn tag(&self) -> u8 {
        match self {
            Self::Queued => 1,
            Self::Running => 2,
            Self::Paused => 3,
            Self::Cancelled => 4,
            Self::Completed => 5,
            Self::Failed(_) => 6,
        }
    }
}

/// Description supplied when creating a job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JobSpec {
    pub array_uuid: Uuid,
    pub kind: JobKind,
    pub total_units: u64,
    pub throttle: Option<Throttle>,
}

/// Errors returned by job operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobError {
    UnknownJob(JobId),
    ArrayUuidZero,
    InvalidTotalUnits,
    InvalidThrottle,
    ConflictingJob { existing: JobId },
    InvalidState { job: JobId, state: JobState },
    ProgressBackwards { previous: u64, requested: u64 },
    ProgressOutOfRange { requested: u64, total: u64 },
    ThrottleExceeded { allowed: u64, requested: u64 },
    CheckpointError,
    CorruptCheckpoint,
    ConflictingCheckpoints { array_uuid: Uuid },
    JobLimitReached,
    IdOverflow,
}

/// Observable state of one job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    id: JobId,
    array_uuid: Uuid,
    kind: JobKind,
    total_units: u64,
    completed_units: u64,
    state: JobState,
    throttle: Option<Throttle>,
    tokens: u64,
    last_refill_ms: u64,
    created_at_ms: u64,
    last_update_ms: u64,
}

impl Job {
    pub const fn id(&self) -> JobId {
        self.id
    }

    pub const fn array_uuid(&self) -> Uuid {
        self.array_uuid
    }

    pub const fn kind(&self) -> JobKind {
        self.kind
    }

    pub const fn total_units(&self) -> u64 {
        self.total_units
    }

    pub const fn completed_units(&self) -> u64 {
        self.completed_units
    }

    pub fn state(&self) -> &JobState {
        &self.state
    }

    pub const fn throttle(&self) -> Option<Throttle> {
        self.throttle
    }

    pub const fn available_tokens(&self) -> u64 {
        self.tokens
    }

    pub const fn created_at_ms(&self) -> u64 {
        self.created_at_ms
    }

    pub const fn last_update_ms(&self) -> u64 {
        self.last_update_ms
    }
}

/// Event kind emitted by the manager.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobEventKind {
    Created,
    Started,
    Progress {
        completed_units: u64,
        total_units: u64,
    },
    Paused,
    Resumed,
    Cancelled,
    Completed,
    Failed {
        reason: String,
    },
    Restored {
        paused: bool,
    },
}

/// One ordered event in the in-memory stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobEvent {
    pub sequence: u64,
    pub timestamp_ms: TimestampMs,
    pub job_id: JobId,
    pub array_uuid: Uuid,
    pub kind: JobKind,
    pub event: JobEventKind,
}

/// Durable checkpoint record for one job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobCheckpoint {
    pub job_id: JobId,
    pub array_uuid: Uuid,
    pub kind: JobKind,
    pub total_units: u64,
    pub completed_units: u64,
    pub state: JobState,
    pub throttle: Option<Throttle>,
    pub tokens: u64,
    pub last_refill_ms: u64,
    pub created_at_ms: u64,
    pub last_update_ms: u64,
}

/// Storage abstraction for durable job checkpoints.
pub trait CheckpointStore {
    type Error;

    /// Insert or replace one checkpoint by job id.
    fn save(&mut self, checkpoint: &JobCheckpoint) -> Result<(), Self::Error>;
    /// Load every stored checkpoint.
    fn load_all(&mut self) -> Result<Vec<JobCheckpoint>, Self::Error>;
}

/// In-memory checkpoint store used by tests and simple adapters.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MemoryCheckpointStore {
    entries: Vec<JobCheckpoint>,
}

impl MemoryCheckpointStore {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    pub fn entries(&self) -> &[JobCheckpoint] {
        &self.entries
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

impl CheckpointStore for MemoryCheckpointStore {
    type Error = ();

    fn save(&mut self, checkpoint: &JobCheckpoint) -> Result<(), Self::Error> {
        if let Some(existing) = self
            .entries
            .iter_mut()
            .find(|entry| entry.job_id == checkpoint.job_id)
        {
            *existing = checkpoint.clone();
        } else {
            self.entries.push(checkpoint.clone());
        }
        Ok(())
    }

    fn load_all(&mut self) -> Result<Vec<JobCheckpoint>, Self::Error> {
        Ok(self.entries.clone())
    }
}

fn put_u32(buffer: &mut Vec<u8>, value: u32) {
    buffer.extend_from_slice(&value.to_le_bytes());
}

fn put_u64(buffer: &mut Vec<u8>, value: u64) {
    buffer.extend_from_slice(&value.to_le_bytes());
}

fn read_u32(bytes: &[u8], cursor: &mut usize) -> Result<u32, JobError> {
    let end = cursor.checked_add(4).ok_or(JobError::CorruptCheckpoint)?;
    let slice = bytes.get(*cursor..end).ok_or(JobError::CorruptCheckpoint)?;
    let mut raw = [0u8; 4];
    raw.copy_from_slice(slice);
    *cursor = end;
    Ok(u32::from_le_bytes(raw))
}

fn read_u64(bytes: &[u8], cursor: &mut usize) -> Result<u64, JobError> {
    let end = cursor.checked_add(8).ok_or(JobError::CorruptCheckpoint)?;
    let slice = bytes.get(*cursor..end).ok_or(JobError::CorruptCheckpoint)?;
    let mut raw = [0u8; 8];
    raw.copy_from_slice(slice);
    *cursor = end;
    Ok(u64::from_le_bytes(raw))
}

fn read_u8(bytes: &[u8], cursor: &mut usize) -> Result<u8, JobError> {
    let value = *bytes.get(*cursor).ok_or(JobError::CorruptCheckpoint)?;
    *cursor += 1;
    Ok(value)
}

fn read_exact<'a>(
    bytes: &'a [u8],
    cursor: &mut usize,
    length: usize,
) -> Result<&'a [u8], JobError> {
    let end = cursor
        .checked_add(length)
        .ok_or(JobError::CorruptCheckpoint)?;
    let slice = bytes.get(*cursor..end).ok_or(JobError::CorruptCheckpoint)?;
    *cursor = end;
    Ok(slice)
}

impl JobCheckpoint {
    /// Encode this checkpoint into a checksummed, versioned byte record.
    pub fn encode(&self) -> Vec<u8> {
        let mut buffer = Vec::new();
        buffer.extend_from_slice(&CHECKPOINT_MAGIC);
        buffer.push(CHECKPOINT_VERSION);
        put_u64(&mut buffer, self.job_id.0);
        buffer.extend_from_slice(&self.array_uuid);
        buffer.push(self.kind.code());
        put_u64(&mut buffer, self.total_units);
        put_u64(&mut buffer, self.completed_units);
        buffer.push(self.state.tag());
        if let JobState::Failed(reason) = &self.state {
            let bytes = reason.as_bytes();
            let length = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
            put_u32(&mut buffer, length);
            buffer.extend_from_slice(bytes);
        }
        match self.throttle {
            Some(throttle) => {
                buffer.push(1);
                put_u64(&mut buffer, throttle.units_per_second);
                put_u64(&mut buffer, throttle.burst_units);
            }
            None => buffer.push(0),
        }
        put_u64(&mut buffer, self.tokens);
        put_u64(&mut buffer, self.last_refill_ms);
        put_u64(&mut buffer, self.created_at_ms);
        put_u64(&mut buffer, self.last_update_ms);
        let checksum = crc32c(&buffer);
        put_u32(&mut buffer, checksum);
        buffer
    }

    /// Decode and validate a checkpoint record.
    pub fn decode(bytes: &[u8]) -> Result<Self, JobError> {
        if bytes.len() < 8 + 1 + 4 {
            return Err(JobError::CorruptCheckpoint);
        }
        let payload_end = bytes.len() - 4;
        let mut checksum_bytes = [0u8; 4];
        checksum_bytes.copy_from_slice(&bytes[payload_end..]);
        let stored_checksum = u32::from_le_bytes(checksum_bytes);
        if stored_checksum != crc32c(&bytes[..payload_end]) {
            return Err(JobError::CorruptCheckpoint);
        }
        let mut cursor = 0usize;
        if read_exact(bytes, &mut cursor, 8)? != CHECKPOINT_MAGIC {
            return Err(JobError::CorruptCheckpoint);
        }
        if read_u8(bytes, &mut cursor)? != CHECKPOINT_VERSION {
            return Err(JobError::CorruptCheckpoint);
        }
        let job_id = JobId(read_u64(bytes, &mut cursor)?);
        if job_id.0 == 0 {
            return Err(JobError::CorruptCheckpoint);
        }
        let mut array_uuid = [0u8; 16];
        array_uuid.copy_from_slice(read_exact(bytes, &mut cursor, 16)?);
        let kind =
            JobKind::from_code(read_u8(bytes, &mut cursor)?).ok_or(JobError::CorruptCheckpoint)?;
        let total_units = read_u64(bytes, &mut cursor)?;
        let completed_units = read_u64(bytes, &mut cursor)?;
        if total_units == 0 || completed_units > total_units {
            return Err(JobError::CorruptCheckpoint);
        }
        let state_tag = read_u8(bytes, &mut cursor)?;
        let state = match state_tag {
            1 => JobState::Queued,
            2 => JobState::Running,
            3 => JobState::Paused,
            4 => JobState::Cancelled,
            5 => JobState::Completed,
            6 => {
                let length = read_u32(bytes, &mut cursor)? as usize;
                let reason = read_exact(bytes, &mut cursor, length)?;
                let reason =
                    core::str::from_utf8(reason).map_err(|_| JobError::CorruptCheckpoint)?;
                JobState::Failed(String::from(reason))
            }
            _ => return Err(JobError::CorruptCheckpoint),
        };
        let throttle = match read_u8(bytes, &mut cursor)? {
            0 => None,
            1 => Some(Throttle {
                units_per_second: read_u64(bytes, &mut cursor)?,
                burst_units: read_u64(bytes, &mut cursor)?,
            }),
            _ => return Err(JobError::CorruptCheckpoint),
        };
        if let Some(throttle) = throttle
            && !throttle.is_valid()
        {
            return Err(JobError::CorruptCheckpoint);
        }
        let tokens = read_u64(bytes, &mut cursor)?;
        if let Some(throttle) = throttle
            && tokens > throttle.burst_units
        {
            return Err(JobError::CorruptCheckpoint);
        }
        let checkpoint = Self {
            job_id,
            array_uuid,
            kind,
            total_units,
            completed_units,
            state,
            throttle,
            tokens,
            last_refill_ms: read_u64(bytes, &mut cursor)?,
            created_at_ms: read_u64(bytes, &mut cursor)?,
            last_update_ms: read_u64(bytes, &mut cursor)?,
        };
        if cursor != payload_end {
            return Err(JobError::CorruptCheckpoint);
        }
        Ok(checkpoint)
    }
}

/// Deterministic job manager.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobManager {
    jobs: Vec<Job>,
    next_job_id: u64,
    events: Vec<JobEvent>,
    next_event_sequence: u64,
}

impl Default for JobManager {
    fn default() -> Self {
        Self::new()
    }
}

impl JobManager {
    pub fn new() -> Self {
        Self {
            jobs: Vec::new(),
            next_job_id: 1,
            events: Vec::new(),
            next_event_sequence: 1,
        }
    }

    pub fn job(&self, id: JobId) -> Option<&Job> {
        self.jobs.iter().find(|job| job.id == id)
    }

    pub fn jobs(&self) -> &[Job] {
        &self.jobs
    }

    pub fn events(&self) -> &[JobEvent] {
        &self.events
    }

    pub fn events_since(&self, sequence: u64) -> impl Iterator<Item = &JobEvent> {
        self.events
            .iter()
            .filter(move |event| event.sequence > sequence)
    }

    fn push_event(
        &mut self,
        job_id: JobId,
        array_uuid: Uuid,
        kind: JobKind,
        event: JobEventKind,
        timestamp_ms: u64,
    ) {
        let sequence = self.next_event_sequence;
        self.next_event_sequence = self.next_event_sequence.saturating_add(1);
        self.events.push(JobEvent {
            sequence,
            timestamp_ms,
            job_id,
            array_uuid,
            kind,
            event,
        });
        if self.events.len() > MAX_EVENT_HISTORY {
            let excess = self.events.len() - MAX_EVENT_HISTORY;
            self.events.drain(..excess);
        }
    }

    fn active_for_array(&self, array_uuid: Uuid) -> Option<JobId> {
        self.jobs
            .iter()
            .find(|job| job.array_uuid == array_uuid && !job.state.is_terminal())
            .map(|job| job.id)
    }

    fn refill(job: &mut Job, now_ms: u64) {
        if let Some(throttle) = job.throttle {
            let elapsed = now_ms.saturating_sub(job.last_refill_ms);
            let earned = ((u128::from(elapsed) * u128::from(throttle.units_per_second)) / 1000)
                .min(u128::from(u64::MAX)) as u64;
            job.tokens = job.tokens.saturating_add(earned).min(throttle.burst_units);
            job.last_refill_ms = now_ms;
        }
    }

    pub fn create_job(&mut self, spec: JobSpec, now_ms: u64) -> Result<JobId, JobError> {
        if spec.array_uuid == [0u8; 16] {
            return Err(JobError::ArrayUuidZero);
        }
        if spec.total_units == 0 {
            return Err(JobError::InvalidTotalUnits);
        }
        if let Some(throttle) = spec.throttle
            && !throttle.is_valid()
        {
            return Err(JobError::InvalidThrottle);
        }
        if let Some(existing) = self.active_for_array(spec.array_uuid) {
            return Err(JobError::ConflictingJob { existing });
        }
        if self.jobs.len() >= MAX_JOBS {
            return Err(JobError::JobLimitReached);
        }
        let id = JobId(self.next_job_id);
        self.next_job_id = self
            .next_job_id
            .checked_add(1)
            .ok_or(JobError::IdOverflow)?;
        let tokens = spec.throttle.map_or(0, |throttle| throttle.burst_units);
        self.jobs.push(Job {
            id,
            array_uuid: spec.array_uuid,
            kind: spec.kind,
            total_units: spec.total_units,
            completed_units: 0,
            state: JobState::Queued,
            throttle: spec.throttle,
            tokens,
            last_refill_ms: now_ms,
            created_at_ms: now_ms,
            last_update_ms: now_ms,
        });
        self.push_event(
            id,
            spec.array_uuid,
            spec.kind,
            JobEventKind::Created,
            now_ms,
        );
        Ok(id)
    }

    pub fn start_job(&mut self, id: JobId, now_ms: u64) -> Result<(), JobError> {
        let (array_uuid, kind) = {
            let job = self
                .jobs
                .iter_mut()
                .find(|job| job.id == id)
                .ok_or(JobError::UnknownJob(id))?;
            if job.state != JobState::Queued {
                return Err(JobError::InvalidState {
                    job: id,
                    state: job.state.clone(),
                });
            }
            job.state = JobState::Running;
            job.last_refill_ms = now_ms;
            job.last_update_ms = now_ms;
            (job.array_uuid, job.kind)
        };
        self.push_event(id, array_uuid, kind, JobEventKind::Started, now_ms);
        Ok(())
    }

    /// Available progress budget for a running job at `now_ms`.
    pub fn available_budget(&mut self, id: JobId, now_ms: u64) -> Result<u64, JobError> {
        let job = self
            .jobs
            .iter_mut()
            .find(|job| job.id == id)
            .ok_or(JobError::UnknownJob(id))?;
        if job.state != JobState::Running {
            return Err(JobError::InvalidState {
                job: id,
                state: job.state.clone(),
            });
        }
        if job.throttle.is_none() {
            return Ok(job.total_units - job.completed_units);
        }
        Self::refill(job, now_ms);
        Ok(job.tokens.min(job.total_units - job.completed_units))
    }

    pub fn report_progress(
        &mut self,
        id: JobId,
        completed_units: u64,
        now_ms: u64,
    ) -> Result<(), JobError> {
        let (array_uuid, kind, total_units, finished) = {
            let job = self
                .jobs
                .iter_mut()
                .find(|job| job.id == id)
                .ok_or(JobError::UnknownJob(id))?;
            if job.state != JobState::Running {
                return Err(JobError::InvalidState {
                    job: id,
                    state: job.state.clone(),
                });
            }
            if completed_units < job.completed_units {
                return Err(JobError::ProgressBackwards {
                    previous: job.completed_units,
                    requested: completed_units,
                });
            }
            if completed_units > job.total_units {
                return Err(JobError::ProgressOutOfRange {
                    requested: completed_units,
                    total: job.total_units,
                });
            }
            let delta = completed_units - job.completed_units;
            if job.throttle.is_some() {
                Self::refill(job, now_ms);
                if delta > job.tokens {
                    return Err(JobError::ThrottleExceeded {
                        allowed: job.tokens,
                        requested: delta,
                    });
                }
                job.tokens -= delta;
            }
            job.completed_units = completed_units;
            job.last_update_ms = now_ms;
            let finished = completed_units == job.total_units;
            if finished {
                job.state = JobState::Completed;
            }
            (job.array_uuid, job.kind, job.total_units, finished)
        };
        self.push_event(
            id,
            array_uuid,
            kind,
            JobEventKind::Progress {
                completed_units,
                total_units,
            },
            now_ms,
        );
        if finished {
            self.push_event(id, array_uuid, kind, JobEventKind::Completed, now_ms);
        }
        Ok(())
    }

    pub fn pause_job(&mut self, id: JobId, now_ms: u64) -> Result<(), JobError> {
        let (array_uuid, kind) = {
            let job = self
                .jobs
                .iter_mut()
                .find(|job| job.id == id)
                .ok_or(JobError::UnknownJob(id))?;
            if job.state != JobState::Running {
                return Err(JobError::InvalidState {
                    job: id,
                    state: job.state.clone(),
                });
            }
            Self::refill(job, now_ms);
            job.state = JobState::Paused;
            job.last_update_ms = now_ms;
            (job.array_uuid, job.kind)
        };
        self.push_event(id, array_uuid, kind, JobEventKind::Paused, now_ms);
        Ok(())
    }

    pub fn resume_job(&mut self, id: JobId, now_ms: u64) -> Result<(), JobError> {
        let (array_uuid, kind) = {
            let job = self
                .jobs
                .iter_mut()
                .find(|job| job.id == id)
                .ok_or(JobError::UnknownJob(id))?;
            if job.state != JobState::Paused {
                return Err(JobError::InvalidState {
                    job: id,
                    state: job.state.clone(),
                });
            }
            job.state = JobState::Running;
            job.last_refill_ms = now_ms;
            job.last_update_ms = now_ms;
            (job.array_uuid, job.kind)
        };
        self.push_event(id, array_uuid, kind, JobEventKind::Resumed, now_ms);
        Ok(())
    }

    pub fn cancel_job(&mut self, id: JobId, now_ms: u64) -> Result<(), JobError> {
        let (array_uuid, kind) = {
            let job = self
                .jobs
                .iter_mut()
                .find(|job| job.id == id)
                .ok_or(JobError::UnknownJob(id))?;
            if job.state.is_terminal() {
                return Err(JobError::InvalidState {
                    job: id,
                    state: job.state.clone(),
                });
            }
            job.state = JobState::Cancelled;
            job.last_update_ms = now_ms;
            (job.array_uuid, job.kind)
        };
        self.push_event(id, array_uuid, kind, JobEventKind::Cancelled, now_ms);
        Ok(())
    }

    pub fn fail_job(&mut self, id: JobId, reason: &str, now_ms: u64) -> Result<(), JobError> {
        let (array_uuid, kind, message) = {
            let job = self
                .jobs
                .iter_mut()
                .find(|job| job.id == id)
                .ok_or(JobError::UnknownJob(id))?;
            if job.state.is_terminal() {
                return Err(JobError::InvalidState {
                    job: id,
                    state: job.state.clone(),
                });
            }
            let message = String::from(reason);
            job.state = JobState::Failed(message.clone());
            job.last_update_ms = now_ms;
            (job.array_uuid, job.kind, message)
        };
        self.push_event(
            id,
            array_uuid,
            kind,
            JobEventKind::Failed { reason: message },
            now_ms,
        );
        Ok(())
    }

    fn checkpoint_of(job: &Job) -> JobCheckpoint {
        JobCheckpoint {
            job_id: job.id,
            array_uuid: job.array_uuid,
            kind: job.kind,
            total_units: job.total_units,
            completed_units: job.completed_units,
            state: job.state.clone(),
            throttle: job.throttle,
            tokens: job.tokens,
            last_refill_ms: job.last_refill_ms,
            created_at_ms: job.created_at_ms,
            last_update_ms: job.last_update_ms,
        }
    }

    pub fn save_checkpoint<S: CheckpointStore>(
        &self,
        id: JobId,
        store: &mut S,
    ) -> Result<(), JobError> {
        let job = self.job(id).ok_or(JobError::UnknownJob(id))?;
        store
            .save(&Self::checkpoint_of(job))
            .map_err(|_| JobError::CheckpointError)
    }

    pub fn save_all<S: CheckpointStore>(&self, store: &mut S) -> Result<(), JobError> {
        for job in &self.jobs {
            store
                .save(&Self::checkpoint_of(job))
                .map_err(|_| JobError::CheckpointError)?;
        }
        Ok(())
    }

    /// Restore active jobs from checkpoints. A job that was `Running` when
    /// checkpointed is restored as `Paused` so the new process must
    /// explicitly resume it. Terminal jobs are not restored. Conflicting
    /// active jobs for one array, duplicate ids, and malformed checkpoints
    /// are rejected.
    pub fn restore<S: CheckpointStore>(store: &mut S) -> Result<Self, JobError> {
        let checkpoints = store.load_all().map_err(|_| JobError::CheckpointError)?;
        let mut manager = Self::new();
        let mut max_id = 0u64;
        for checkpoint in checkpoints {
            if checkpoint.job_id.0 == 0
                || checkpoint.total_units == 0
                || checkpoint.completed_units > checkpoint.total_units
            {
                return Err(JobError::CorruptCheckpoint);
            }
            if manager.jobs.iter().any(|job| job.id == checkpoint.job_id) {
                return Err(JobError::CorruptCheckpoint);
            }
            max_id = max_id.max(checkpoint.job_id.0);
            if checkpoint.state.is_terminal() {
                continue;
            }
            if manager.active_for_array(checkpoint.array_uuid).is_some() {
                return Err(JobError::ConflictingCheckpoints {
                    array_uuid: checkpoint.array_uuid,
                });
            }
            let was_running = checkpoint.state == JobState::Running;
            let state = if was_running {
                JobState::Paused
            } else {
                checkpoint.state
            };
            let job = Job {
                id: checkpoint.job_id,
                array_uuid: checkpoint.array_uuid,
                kind: checkpoint.kind,
                total_units: checkpoint.total_units,
                completed_units: checkpoint.completed_units,
                state,
                throttle: checkpoint.throttle,
                tokens: checkpoint.tokens,
                last_refill_ms: checkpoint.last_refill_ms,
                created_at_ms: checkpoint.created_at_ms,
                last_update_ms: checkpoint.last_update_ms,
            };
            manager.push_event(
                job.id,
                job.array_uuid,
                job.kind,
                JobEventKind::Restored {
                    paused: was_running,
                },
                job.last_update_ms,
            );
            manager.jobs.push(job);
        }
        manager.jobs.sort_by_key(|job| job.id);
        manager.next_job_id = max_id.checked_add(1).ok_or(JobError::IdOverflow)?;
        Ok(manager)
    }
}
