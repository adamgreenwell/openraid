//! Versioned OpenRAID control protocol types and an in-process job service.
//!
//! This crate defines the v1 protocol envelope, typed methods/results, error
//! codes, version negotiation, capability discovery, and a service that
//! exposes the portable job manager. Local socket/named-pipe transports,
//! peer authentication, and generated client stubs are separate platform work
//! tracked under the control API issue. On Unix it also provides the
//! [`daemon`] accept-loop implementation and the `openraidd` binary.

use openraid_jobs::{
    Job, JobError, JobEvent, JobEventKind, JobId, JobKind, JobManager, JobSpec, JobState, Throttle,
};
use serde::{Deserialize, Serialize};

pub const API_MAJOR: u16 = 1;
pub const API_MINOR: u16 = 0;
pub const PROTOCOL: &str = "openraid-control";

/// Maximum number of events returned by one `list_events` request.
pub const MAX_EVENT_PAGE: usize = 256;

#[cfg(all(unix, any(target_os = "linux", target_os = "macos")))]
pub mod daemon;
mod transport;
#[cfg(all(unix, any(target_os = "linux", target_os = "macos")))]
mod unix;
#[cfg(windows)]
mod windows;

pub use transport::{
    ClientError, ClientTransport, ControlClient, InProcessTransport, MAX_FRAME_BYTES, ServeOutcome,
    TransportError, encode_frame, read_frame, write_frame,
};
#[cfg(all(unix, any(target_os = "linux", target_os = "macos")))]
pub use unix::{
    AcceptOutcome, UnixClient, UnixServer, ensure_private_socket_directory, wait_readable,
};
#[cfg(windows)]
pub use windows::{WindowsClient, WindowsServer};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ApiVersion {
    pub major: u16,
    pub minor: u16,
}

impl ApiVersion {
    pub const CURRENT: Self = Self {
        major: API_MAJOR,
        minor: API_MINOR,
    };
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub id: u64,
    pub api: ApiVersion,
    pub method: Method,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Method {
    Capabilities,
    CreateJob {
        array_uuid: String,
        kind: JobKindName,
        total_units: u64,
        throttle: Option<ThrottleSpec>,
        now_ms: u64,
    },
    GetJob {
        job: u64,
    },
    ListJobs,
    StartJob {
        job: u64,
        now_ms: u64,
    },
    PauseJob {
        job: u64,
        now_ms: u64,
    },
    ResumeJob {
        job: u64,
        now_ms: u64,
    },
    CancelJob {
        job: u64,
        now_ms: u64,
    },
    FailJob {
        job: u64,
        reason: String,
        now_ms: u64,
    },
    ReportProgress {
        job: u64,
        completed_units: u64,
        now_ms: u64,
    },
    AvailableBudget {
        job: u64,
        now_ms: u64,
    },
    ListEvents {
        after_sequence: u64,
        limit: Option<u32>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Response {
    pub id: u64,
    pub api: ApiVersion,
    pub ok: bool,
    pub result: Option<ResultBody>,
    pub error: Option<ControlError>,
}

impl Response {
    fn ok(id: u64, result: ResultBody) -> Self {
        Self {
            id,
            api: ApiVersion::CURRENT,
            ok: true,
            result: Some(result),
            error: None,
        }
    }

    fn error(id: u64, error: ControlError) -> Self {
        Self {
            id,
            api: ApiVersion::CURRENT,
            ok: false,
            result: None,
            error: Some(error),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ResultBody {
    Capabilities {
        capabilities: Capabilities,
    },
    Job {
        job: JobView,
    },
    Jobs {
        jobs: Vec<JobView>,
    },
    Events {
        events: Vec<EventView>,
        next_after_sequence: u64,
        has_more: bool,
    },
    Budget {
        allowed_units: u64,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Capabilities {
    pub protocol: String,
    pub api_major: u16,
    pub api_minor: u16,
    pub job_kinds: Vec<JobKindName>,
    pub methods: Vec<String>,
    pub event_stream: bool,
    pub plan_apply: bool,
    pub inspection: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum JobKindName {
    Scrub,
    Rebuild,
    Certify,
    Zero,
    QuickZero,
}

impl JobKindName {
    fn to_job_kind(self) -> JobKind {
        match self {
            Self::Scrub => JobKind::Scrub,
            Self::Rebuild => JobKind::Rebuild,
            Self::Certify => JobKind::Certify,
            Self::Zero => JobKind::Zero,
            Self::QuickZero => JobKind::QuickZero,
        }
    }

    fn from_job_kind(kind: JobKind) -> Self {
        match kind {
            JobKind::Scrub => Self::Scrub,
            JobKind::Rebuild => Self::Rebuild,
            JobKind::Certify => Self::Certify,
            JobKind::Zero => Self::Zero,
            JobKind::QuickZero => Self::QuickZero,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ThrottleSpec {
    pub units_per_second: u64,
    pub burst_units: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum JobStateView {
    Queued,
    Running,
    Paused,
    Cancelled,
    Completed,
    Failed { reason: String },
}

impl JobStateView {
    fn from_state(state: &JobState) -> Self {
        match state {
            JobState::Queued => Self::Queued,
            JobState::Running => Self::Running,
            JobState::Paused => Self::Paused,
            JobState::Cancelled => Self::Cancelled,
            JobState::Completed => Self::Completed,
            JobState::Failed(reason) => Self::Failed {
                reason: reason.clone(),
            },
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct JobView {
    pub id: u64,
    pub array_uuid: String,
    pub kind: JobKindName,
    pub state: JobStateView,
    pub completed_units: u64,
    pub total_units: u64,
    pub throttle: Option<ThrottleSpec>,
    pub available_tokens: u64,
    pub created_at_ms: u64,
    pub last_update_ms: u64,
}

impl JobView {
    fn from_job(job: &Job) -> Self {
        Self {
            id: job.id().0,
            array_uuid: hex_uuid(&job.array_uuid()),
            kind: JobKindName::from_job_kind(job.kind()),
            state: JobStateView::from_state(job.state()),
            completed_units: job.completed_units(),
            total_units: job.total_units(),
            throttle: job.throttle().map(|throttle| ThrottleSpec {
                units_per_second: throttle.units_per_second,
                burst_units: throttle.burst_units,
            }),
            available_tokens: job.available_tokens(),
            created_at_ms: job.created_at_ms(),
            last_update_ms: job.last_update_ms(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum EventKindView {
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

impl EventKindView {
    fn from_kind(kind: &JobEventKind) -> Self {
        match kind {
            JobEventKind::Created => Self::Created,
            JobEventKind::Started => Self::Started,
            JobEventKind::Progress {
                completed_units,
                total_units,
            } => Self::Progress {
                completed_units: *completed_units,
                total_units: *total_units,
            },
            JobEventKind::Paused => Self::Paused,
            JobEventKind::Resumed => Self::Resumed,
            JobEventKind::Cancelled => Self::Cancelled,
            JobEventKind::Completed => Self::Completed,
            JobEventKind::Failed { reason } => Self::Failed {
                reason: reason.clone(),
            },
            JobEventKind::Restored { paused } => Self::Restored { paused: *paused },
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct EventView {
    pub sequence: u64,
    pub timestamp_ms: u64,
    pub job_id: u64,
    pub array_uuid: String,
    pub kind: JobKindName,
    pub event: EventKindView,
}

impl EventView {
    fn from_event(event: &JobEvent) -> Self {
        Self {
            sequence: event.sequence,
            timestamp_ms: event.timestamp_ms,
            job_id: event.job_id.0,
            array_uuid: hex_uuid(&event.array_uuid),
            kind: JobKindName::from_job_kind(event.kind),
            event: EventKindView::from_kind(&event.event),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    InvalidRequest,
    UnsupportedVersion,
    InvalidArgument,
    NotFound,
    Conflict,
    InvalidState,
    ThrottleExceeded,
    ResourceExhausted,
    Unsupported,
    Internal,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ControlError {
    pub code: ErrorCode,
    pub message: String,
}

impl ControlError {
    fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    fn from_job(error: JobError) -> Self {
        let (code, message) = match error {
            JobError::UnknownJob(id) => (ErrorCode::NotFound, format!("unknown job {}", id.0)),
            JobError::ArrayUuidZero => (
                ErrorCode::InvalidArgument,
                "array UUID must not be zero".to_string(),
            ),
            JobError::InvalidTotalUnits => (
                ErrorCode::InvalidArgument,
                "total_units must be non-zero".to_string(),
            ),
            JobError::InvalidThrottle => (
                ErrorCode::InvalidArgument,
                "throttle rate and burst must be non-zero".to_string(),
            ),
            JobError::ConflictingJob { existing } => (
                ErrorCode::Conflict,
                format!("array already has active job {}", existing.0),
            ),
            JobError::InvalidState { job, state } => (
                ErrorCode::InvalidState,
                format!("job {} is not in a valid state ({state:?})", job.0),
            ),
            JobError::ProgressBackwards {
                previous,
                requested,
            } => (
                ErrorCode::InvalidArgument,
                format!("progress went backwards from {previous} to {requested}"),
            ),
            JobError::ProgressOutOfRange { requested, total } => (
                ErrorCode::InvalidArgument,
                format!("progress {requested} exceeds total {total}"),
            ),
            JobError::ThrottleExceeded { allowed, requested } => (
                ErrorCode::ThrottleExceeded,
                format!("throttle allows {allowed} units, requested {requested}"),
            ),
            JobError::CheckpointError => (
                ErrorCode::Internal,
                "checkpoint operation failed".to_string(),
            ),
            JobError::CorruptCheckpoint => {
                (ErrorCode::Internal, "checkpoint is corrupt".to_string())
            }
            JobError::ConflictingCheckpoints { .. } => (
                ErrorCode::Conflict,
                "checkpoint set contains conflicting active jobs".to_string(),
            ),
            JobError::JobLimitReached => (
                ErrorCode::ResourceExhausted,
                format!("job limit reached (maximum {})", openraid_jobs::MAX_JOBS),
            ),
            JobError::IdOverflow => (ErrorCode::Internal, "job id space exhausted".to_string()),
        };
        Self { code, message }
    }
}

fn hex_uuid(uuid: &[u8; 16]) -> String {
    let mut text = String::with_capacity(32);
    for byte in uuid {
        text.push_str(&format!("{byte:02x}"));
    }
    text
}

fn parse_uuid(text: &str) -> Result<[u8; 16], ControlError> {
    if text.len() != 32 {
        return Err(ControlError::new(
            ErrorCode::InvalidArgument,
            "array_uuid must be 32 hex characters",
        ));
    }
    let mut uuid = [0u8; 16];
    for (index, slot) in uuid.iter_mut().enumerate() {
        let start = index * 2;
        *slot = u8::from_str_radix(&text[start..start + 2], 16).map_err(|_| {
            ControlError::new(
                ErrorCode::InvalidArgument,
                "array_uuid contains non-hex characters",
            )
        })?;
    }
    if uuid.iter().all(|byte| *byte == 0) {
        return Err(ControlError::new(
            ErrorCode::InvalidArgument,
            "array_uuid must not be zero",
        ));
    }
    Ok(uuid)
}

fn method_names() -> Vec<String> {
    [
        "capabilities",
        "create_job",
        "get_job",
        "list_jobs",
        "start_job",
        "pause_job",
        "resume_job",
        "cancel_job",
        "fail_job",
        "report_progress",
        "available_budget",
        "list_events",
    ]
    .iter()
    .map(|name| (*name).to_string())
    .collect()
}

/// In-process service implementing the job portion of control API v1.
#[derive(Debug, Clone, Default)]
pub struct ControlService {
    jobs: JobManager,
}

impl ControlService {
    pub fn new() -> Self {
        Self {
            jobs: JobManager::new(),
        }
    }

    pub fn with_jobs(jobs: JobManager) -> Self {
        Self { jobs }
    }

    pub fn jobs(&self) -> &JobManager {
        &self.jobs
    }

    pub fn jobs_mut(&mut self) -> &mut JobManager {
        &mut self.jobs
    }

    fn job_view(&self, id: JobId) -> Result<JobView, ControlError> {
        self.jobs
            .job(id)
            .map(JobView::from_job)
            .ok_or_else(|| ControlError::from_job(JobError::UnknownJob(id)))
    }

    pub fn handle(&mut self, request: &Request) -> Response {
        if request.api.major != API_MAJOR || request.api.minor > API_MINOR {
            return Response::error(
                request.id,
                ControlError::new(
                    ErrorCode::UnsupportedVersion,
                    format!("server supports API {API_MAJOR}.{API_MINOR}"),
                ),
            );
        }
        match self.dispatch(&request.method) {
            Ok(result) => Response::ok(request.id, result),
            Err(error) => Response::error(request.id, error),
        }
    }

    /// Decode one JSON request, dispatch it, and return one JSON response.
    /// Malformed JSON produces an `invalid_request` response with id 0.
    pub fn handle_json(&mut self, input: &str) -> String {
        let response = match serde_json::from_str::<Request>(input) {
            Ok(request) => self.handle(&request),
            Err(error) => Response::error(
                0,
                ControlError::new(ErrorCode::InvalidRequest, error.to_string()),
            ),
        };
        serde_json::to_string(&response).unwrap_or_else(|_| {
            "{\"id\":0,\"api\":{\"major\":1,\"minor\":0},\"ok\":false,\"result\":null,\"error\":{\"code\":\"internal\",\"message\":\"response serialization failed\"}}".to_string()
        })
    }

    fn dispatch(&mut self, method: &Method) -> Result<ResultBody, ControlError> {
        match method {
            Method::Capabilities => Ok(ResultBody::Capabilities {
                capabilities: Capabilities {
                    protocol: PROTOCOL.to_string(),
                    api_major: API_MAJOR,
                    api_minor: API_MINOR,
                    job_kinds: vec![
                        JobKindName::Scrub,
                        JobKindName::Rebuild,
                        JobKindName::Certify,
                        JobKindName::Zero,
                        JobKindName::QuickZero,
                    ],
                    methods: method_names(),
                    event_stream: true,
                    plan_apply: false,
                    inspection: false,
                },
            }),
            Method::CreateJob {
                array_uuid,
                kind,
                total_units,
                throttle,
                now_ms,
            } => {
                let uuid = parse_uuid(array_uuid)?;
                let id = self
                    .jobs
                    .create_job(
                        JobSpec {
                            array_uuid: uuid,
                            kind: kind.to_job_kind(),
                            total_units: *total_units,
                            throttle: throttle.map(|throttle| Throttle {
                                units_per_second: throttle.units_per_second,
                                burst_units: throttle.burst_units,
                            }),
                        },
                        *now_ms,
                    )
                    .map_err(ControlError::from_job)?;
                Ok(ResultBody::Job {
                    job: self.job_view(id)?,
                })
            }
            Method::GetJob { job } => Ok(ResultBody::Job {
                job: self.job_view(JobId(*job))?,
            }),
            Method::ListJobs => Ok(ResultBody::Jobs {
                jobs: self.jobs.jobs().iter().map(JobView::from_job).collect(),
            }),
            Method::StartJob { job, now_ms } => {
                let id = JobId(*job);
                self.jobs
                    .start_job(id, *now_ms)
                    .map_err(ControlError::from_job)?;
                Ok(ResultBody::Job {
                    job: self.job_view(id)?,
                })
            }
            Method::PauseJob { job, now_ms } => {
                let id = JobId(*job);
                self.jobs
                    .pause_job(id, *now_ms)
                    .map_err(ControlError::from_job)?;
                Ok(ResultBody::Job {
                    job: self.job_view(id)?,
                })
            }
            Method::ResumeJob { job, now_ms } => {
                let id = JobId(*job);
                self.jobs
                    .resume_job(id, *now_ms)
                    .map_err(ControlError::from_job)?;
                Ok(ResultBody::Job {
                    job: self.job_view(id)?,
                })
            }
            Method::CancelJob { job, now_ms } => {
                let id = JobId(*job);
                self.jobs
                    .cancel_job(id, *now_ms)
                    .map_err(ControlError::from_job)?;
                Ok(ResultBody::Job {
                    job: self.job_view(id)?,
                })
            }
            Method::FailJob {
                job,
                reason,
                now_ms,
            } => {
                let id = JobId(*job);
                self.jobs
                    .fail_job(id, reason, *now_ms)
                    .map_err(ControlError::from_job)?;
                Ok(ResultBody::Job {
                    job: self.job_view(id)?,
                })
            }
            Method::ReportProgress {
                job,
                completed_units,
                now_ms,
            } => {
                let id = JobId(*job);
                self.jobs
                    .report_progress(id, *completed_units, *now_ms)
                    .map_err(ControlError::from_job)?;
                Ok(ResultBody::Job {
                    job: self.job_view(id)?,
                })
            }
            Method::AvailableBudget { job, now_ms } => {
                let allowed_units = self
                    .jobs
                    .available_budget(JobId(*job), *now_ms)
                    .map_err(ControlError::from_job)?;
                Ok(ResultBody::Budget { allowed_units })
            }
            Method::ListEvents {
                after_sequence,
                limit,
            } => {
                let limit = match limit {
                    None => MAX_EVENT_PAGE,
                    Some(0) => {
                        return Err(ControlError::new(
                            ErrorCode::InvalidArgument,
                            "limit must be between 1 and 256".to_string(),
                        ));
                    }
                    Some(requested) => (*requested as usize).min(MAX_EVENT_PAGE),
                };
                let mut events = Vec::with_capacity(limit);
                let mut has_more = false;
                for event in self.jobs.events_since(*after_sequence) {
                    if events.len() == limit {
                        has_more = true;
                        break;
                    }
                    events.push(event);
                }
                let next_after_sequence = events
                    .last()
                    .map(|event| event.sequence)
                    .unwrap_or(*after_sequence);
                Ok(ResultBody::Events {
                    events: events.into_iter().map(EventView::from_event).collect(),
                    next_after_sequence,
                    has_more,
                })
            }
        }
    }
}
