//! Local control daemon: bounded concurrent accept loop over a Unix socket.
//!
//! The transport primitives in [`crate::unix`] serve one connection at a time
//! and expose peer authentication. This module adds the daemon policy on top:
//! it binds the socket in a private directory, keeps accepting after a rejected
//! peer, bounds concurrent connections, applies idle and per-request deadlines,
//! shares one [`ControlService`] between workers, and removes the socket on
//! shutdown. See `specs/control-api.md` for the contract.
//!
//! Jobs are in memory only; a restart loses job state. Persistence and service
//! supervision are tracked separately.

use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::ControlService;
use crate::transport::{TransportError, read_frame, write_frame};
use crate::unix::{AcceptOutcome, UnixServer, ensure_private_socket_directory, wait_readable};

/// Default maximum number of concurrent client connections.
pub const DEFAULT_MAX_CONNECTIONS: usize = 16;
/// Largest accepted `max_connections` value.
pub const MAX_CONNECTIONS_LIMIT: usize = 1024;
/// Default time a connection may sit idle between requests.
pub const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(30);
/// Default deadline for reading one request and writing its response.
pub const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// Default time shutdown waits for active connections to finish.
pub const DEFAULT_SHUTDOWN_GRACE: Duration = Duration::from_secs(5);

/// How long the accept loop waits for a connection before rechecking shutdown.
const ACCEPT_POLL_INTERVAL: Duration = Duration::from_millis(50);
/// Upper bound for accept-error backoff so a broken listener is not a busy loop.
const MAX_ACCEPT_BACKOFF: Duration = Duration::from_secs(1);
/// I/O waits are sliced so workers notice shutdown without a full request wait.
const IO_SLICE: Duration = Duration::from_millis(100);

/// Configuration for [`Daemon`].
#[derive(Debug, Clone)]
pub struct DaemonConfig {
    /// Path of the Unix-domain socket to bind. Its parent directory must be a
    /// private (0700) directory owned by the service user; if missing it is
    /// created with mode 0700.
    pub socket_path: PathBuf,
    /// Maximum number of concurrent client connections (1..=1024).
    pub max_connections: usize,
    /// Time a connection may wait for its next request before being closed.
    /// Must be greater than zero.
    pub idle_timeout: Duration,
    /// Deadline for reading one request frame and for writing its response.
    /// Must be greater than zero.
    pub request_timeout: Duration,
    /// Time shutdown waits for active connections before detaching workers.
    pub shutdown_grace: Duration,
    /// Whether connection lifecycle events are written to standard error.
    /// Request bodies and control error text are never logged verbatim.
    pub log_events: bool,
}

impl DaemonConfig {
    /// Create a configuration with documented defaults for everything except
    /// the socket path and event logging.
    pub fn new(socket_path: impl Into<PathBuf>) -> Self {
        Self {
            socket_path: socket_path.into(),
            max_connections: DEFAULT_MAX_CONNECTIONS,
            idle_timeout: DEFAULT_IDLE_TIMEOUT,
            request_timeout: DEFAULT_REQUEST_TIMEOUT,
            shutdown_grace: DEFAULT_SHUTDOWN_GRACE,
            log_events: true,
        }
    }

    /// Check the configuration before binding.
    pub fn validate(&self) -> io::Result<()> {
        if self.socket_path.as_os_str().is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "socket path must not be empty",
            ));
        }
        if self.max_connections == 0 || self.max_connections > MAX_CONNECTIONS_LIMIT {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("max_connections must be between 1 and {MAX_CONNECTIONS_LIMIT}"),
            ));
        }
        if self.idle_timeout.is_zero() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "idle_timeout must be greater than zero",
            ));
        }
        if self.request_timeout.is_zero() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "request_timeout must be greater than zero",
            ));
        }
        Ok(())
    }
}

/// Snapshot of daemon counters.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DaemonStats {
    /// Connections accepted and handed to a worker.
    pub accepted: u64,
    /// Connections rejected because the peer UID did not match.
    pub rejected: u64,
    /// Accepted connections closed immediately because the limit was reached.
    pub over_limit: u64,
    /// Connections closed after waiting too long between requests.
    pub idle_timeouts: u64,
    /// Connections closed after exceeding a read or write deadline.
    pub request_timeouts: u64,
    /// Connections closed after a malformed, oversized, or truncated frame.
    pub protocol_errors: u64,
    /// Connections closed after other I/O errors.
    pub io_errors: u64,
    /// Connections currently being served.
    pub active_connections: usize,
}

#[derive(Debug, Default)]
struct Counters {
    accepted: AtomicU64,
    rejected: AtomicU64,
    over_limit: AtomicU64,
    idle_timeouts: AtomicU64,
    request_timeouts: AtomicU64,
    protocol_errors: AtomicU64,
    io_errors: AtomicU64,
    active: AtomicUsize,
}

impl Counters {
    fn snapshot(&self) -> DaemonStats {
        DaemonStats {
            accepted: self.accepted.load(Ordering::Relaxed),
            rejected: self.rejected.load(Ordering::Relaxed),
            over_limit: self.over_limit.load(Ordering::Relaxed),
            idle_timeouts: self.idle_timeouts.load(Ordering::Relaxed),
            request_timeouts: self.request_timeouts.load(Ordering::Relaxed),
            protocol_errors: self.protocol_errors.load(Ordering::Relaxed),
            io_errors: self.io_errors.load(Ordering::Relaxed),
            active_connections: self.active.load(Ordering::Acquire),
        }
    }
}

/// Handle used to request shutdown and inspect a running daemon.
#[derive(Debug, Clone)]
pub struct DaemonHandle {
    shutdown: Arc<AtomicBool>,
    counters: Arc<Counters>,
}

impl DaemonHandle {
    /// Request a graceful shutdown. The accept loop stops within about
    /// 50 milliseconds; active connections are asked to finish through their
    /// normal deadlines and the socket path is removed.
    pub fn shutdown(&self) {
        self.shutdown.store(true, Ordering::SeqCst);
    }

    /// Whether shutdown has been requested.
    pub fn is_shutdown(&self) -> bool {
        self.shutdown.load(Ordering::SeqCst)
    }

    /// Snapshot the connection counters.
    pub fn stats(&self) -> DaemonStats {
        self.counters.snapshot()
    }
}

/// Local control daemon serving the in-memory job service.
pub struct Daemon {
    config: DaemonConfig,
    service: Arc<Mutex<ControlService>>,
    shutdown: Arc<AtomicBool>,
    counters: Arc<Counters>,
}

impl Daemon {
    /// Create a daemon with an empty in-memory control service.
    pub fn new(config: DaemonConfig) -> io::Result<Self> {
        Self::with_service(config, ControlService::new())
    }

    /// Create a daemon around an existing control service.
    pub fn with_service(config: DaemonConfig, service: ControlService) -> io::Result<Self> {
        config.validate()?;
        Ok(Self {
            config,
            service: Arc::new(Mutex::new(service)),
            shutdown: Arc::new(AtomicBool::new(false)),
            counters: Arc::new(Counters::default()),
        })
    }

    /// Get a handle for shutdown and statistics before calling [`Daemon::run`].
    pub fn handle(&self) -> DaemonHandle {
        DaemonHandle {
            shutdown: Arc::clone(&self.shutdown),
            counters: Arc::clone(&self.counters),
        }
    }

    /// Bind the private socket and serve until shutdown is requested.
    ///
    /// Returns `Ok(())` after a clean shutdown, with the socket path removed.
    /// Binding fails if the parent directory is shared, foreign-owned, a
    /// symlink, or not a directory, and if another listener already owns the
    /// socket path.
    pub fn run(self) -> io::Result<()> {
        let server = bind_daemon_socket(&self.config.socket_path)?;
        log_event(
            self.config.log_events,
            &format!(
                "listening on {} (max connections {}, idle timeout {} ms, request timeout {} ms)",
                self.config.socket_path.display(),
                self.config.max_connections,
                self.config.idle_timeout.as_millis(),
                self.config.request_timeout.as_millis(),
            ),
        );
        let result = run_accept_loop(
            &self.config,
            Arc::clone(&self.service),
            Arc::clone(&self.shutdown),
            Arc::clone(&self.counters),
            |timeout| server.accept_timeout(timeout),
        );
        let stats = self.counters.snapshot();
        log_event(
            self.config.log_events,
            &format!(
                "stopped (accepted {}, rejected {}, over limit {}, idle timeouts {}, request timeouts {}, protocol errors {})",
                stats.accepted,
                stats.rejected,
                stats.over_limit,
                stats.idle_timeouts,
                stats.request_timeouts,
                stats.protocol_errors,
            ),
        );
        drop(server);
        result
    }
}

/// Bind a daemon socket without stealing a live endpoint.
///
/// Validate the parent directory first, then probe an existing socket path:
/// a live listener means startup is refused; a confirmed stale socket file is
/// removed only if its identity has not changed, and the new socket is created
/// with [`UnixServer::bind_new`] so a concurrent startup cannot replace a live
/// endpoint. Non-socket paths are refused.
fn bind_daemon_socket(path: &Path) -> io::Result<UnixServer> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    ensure_private_socket_directory(parent)?;
    for _ in 0..4 {
        match std::fs::symlink_metadata(path) {
            Ok(metadata) if metadata.file_type().is_socket() => {
                let identity = (metadata.dev(), metadata.ino());
                if existing_endpoint_is_live(path)? {
                    return Err(io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        "another control daemon is already listening on this socket",
                    ));
                }
                // Stale socket from a process that did not shut down cleanly.
                // Remove it only if it is still the same socket we probed; a
                // concurrent daemon may have replaced it with a live one.
                match std::fs::symlink_metadata(path) {
                    Ok(current)
                        if current.file_type().is_socket()
                            && (current.dev(), current.ino()) == identity =>
                    {
                        match std::fs::remove_file(path) {
                            Ok(()) => {}
                            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                            Err(error) => return Err(error),
                        }
                    }
                    Ok(_) => {}
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error),
                }
                continue;
            }
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "refusing to replace a non-socket path",
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        match UnixServer::bind_new(path) {
            Ok(server) => return Ok(server),
            Err(error) if error.kind() == io::ErrorKind::AddrInUse => continue,
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "control socket path changed concurrently; could not bind",
    ))
}

/// Pause before confirming that a socket connect was not transient.
const STALE_PROBE_CONFIRM_DELAY: Duration = Duration::from_millis(20);

/// Decide whether an existing socket has a live listener.
///
/// A single successful `connect` is not proof on macOS: a connection to a
/// freshly stale socket can transiently succeed. Confirm with a second
/// connection after a short pause. A live listener accepts it even when it is
/// at its connection limit (the kernel queues the connection); a stale socket
/// refuses it. A refused first connection is already conclusive.
fn existing_endpoint_is_live(path: &Path) -> io::Result<bool> {
    let first = match UnixStream::connect(path) {
        Ok(stream) => stream,
        Err(error) if error.kind() == io::ErrorKind::ConnectionRefused => return Ok(false),
        Err(error) => {
            return Err(io::Error::new(
                error.kind(),
                format!("cannot probe existing control socket: {error}"),
            ));
        }
    };
    thread::sleep(STALE_PROBE_CONFIRM_DELAY);
    let confirmed = match UnixStream::connect(path) {
        Ok(stream) => {
            drop(stream);
            Ok(true)
        }
        Err(error) if error.kind() == io::ErrorKind::ConnectionRefused => Ok(false),
        Err(error) => Err(io::Error::new(
            error.kind(),
            format!("cannot probe existing control socket: {error}"),
        )),
    };
    drop(first);
    confirmed
}

/// Bound text that is safe to include in one daemon log line.
///
/// Control-protocol error text comes from the client: it can contain newlines,
/// terminal escapes, NUL bytes, or arbitrarily long variant names. Replace
/// every control character with `?`, cap the result at `max_chars` characters,
/// and mark truncation with a trailing `...`. Request bodies and credentials
/// are never passed here or logged.
pub fn sanitize_log_text(input: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let mut characters: Vec<char> = input
        .chars()
        .take(max_chars)
        .map(|character| {
            if character.is_control() {
                '?'
            } else {
                character
            }
        })
        .collect();
    let truncated = input.chars().count() > max_chars;
    if truncated && characters.len() >= 3 {
        let length = characters.len();
        characters[length - 3] = '.';
        characters[length - 2] = '.';
        characters[length - 1] = '.';
    }
    characters.into_iter().collect()
}

fn log_event(enabled: bool, message: &str) {
    if !enabled {
        return;
    }
    let sanitized = sanitize_log_text(message, 512);
    let mut stderr = io::stderr().lock();
    let _ = writeln!(stderr, "openraidd: {sanitized}");
}

fn reserve_connection(counters: &Counters, max_connections: usize) -> bool {
    let mut current = counters.active.load(Ordering::Acquire);
    loop {
        if current >= max_connections {
            return false;
        }
        match counters.active.compare_exchange_weak(
            current,
            current + 1,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => return true,
            Err(actual) => current = actual,
        }
    }
}

struct ActiveGuard(Arc<Counters>);

impl Drop for ActiveGuard {
    fn drop(&mut self) {
        self.0.active.fetch_sub(1, Ordering::AcqRel);
    }
}

fn reap_finished_workers(workers: &mut Vec<JoinHandle<()>>) {
    let mut index = 0;
    while index < workers.len() {
        if workers[index].is_finished() {
            let handle = workers.swap_remove(index);
            let _ = handle.join();
        } else {
            index += 1;
        }
    }
}

fn run_accept_loop<F>(
    config: &DaemonConfig,
    service: Arc<Mutex<ControlService>>,
    shutdown: Arc<AtomicBool>,
    counters: Arc<Counters>,
    mut accept: F,
) -> io::Result<()>
where
    F: FnMut(Duration) -> io::Result<AcceptOutcome>,
{
    let mut workers: Vec<JoinHandle<()>> = Vec::new();
    let mut accept_backoff = ACCEPT_POLL_INTERVAL;
    loop {
        reap_finished_workers(&mut workers);
        if shutdown.load(Ordering::SeqCst) {
            break;
        }
        match accept(ACCEPT_POLL_INTERVAL) {
            Ok(AcceptOutcome::Timeout) => {
                accept_backoff = ACCEPT_POLL_INTERVAL;
            }
            Ok(AcceptOutcome::PeerRejected) => {
                accept_backoff = ACCEPT_POLL_INTERVAL;
                counters.rejected.fetch_add(1, Ordering::Relaxed);
                log_event(
                    config.log_events,
                    "rejected a connection from a different user",
                );
            }
            Ok(AcceptOutcome::Connection(stream)) => {
                accept_backoff = ACCEPT_POLL_INTERVAL;
                if !reserve_connection(&counters, config.max_connections) {
                    counters.over_limit.fetch_add(1, Ordering::Relaxed);
                    log_event(
                        config.log_events,
                        "connection limit reached; closing new connection",
                    );
                    let _ = stream.shutdown(Shutdown::Both);
                    continue;
                }
                counters.accepted.fetch_add(1, Ordering::Relaxed);
                let worker_service = Arc::clone(&service);
                let worker_shutdown = Arc::clone(&shutdown);
                let worker_counters = Arc::clone(&counters);
                let idle_timeout = config.idle_timeout;
                let request_timeout = config.request_timeout;
                let log_events = config.log_events;
                let spawned = thread::Builder::new()
                    .name("openraidd-connection".to_string())
                    .spawn(move || {
                        let _guard = ActiveGuard(Arc::clone(&worker_counters));
                        serve_connection(
                            stream,
                            worker_service,
                            idle_timeout,
                            request_timeout,
                            worker_shutdown,
                            worker_counters,
                            log_events,
                        );
                    });
                match spawned {
                    Ok(handle) => workers.push(handle),
                    Err(error) => {
                        counters.active.fetch_sub(1, Ordering::AcqRel);
                        counters.io_errors.fetch_add(1, Ordering::Relaxed);
                        log_event(
                            config.log_events,
                            &format!("could not spawn connection worker: {error}"),
                        );
                    }
                }
            }
            Err(error) => {
                log_event(config.log_events, &format!("accept failed: {error}"));
                thread::sleep(accept_backoff);
                accept_backoff = (accept_backoff * 2).min(MAX_ACCEPT_BACKOFF);
            }
        }
    }

    let deadline = Instant::now() + config.shutdown_grace;
    loop {
        reap_finished_workers(&mut workers);
        if counters.active.load(Ordering::Acquire) == 0 || Instant::now() >= deadline {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    reap_finished_workers(&mut workers);
    let remaining = counters.active.load(Ordering::Acquire);
    if remaining > 0 {
        log_event(
            config.log_events,
            &format!("shutdown grace expired with {remaining} active connection(s)"),
        );
    }
    Ok(())
}

fn serve_connection(
    stream: UnixStream,
    service: Arc<Mutex<ControlService>>,
    idle_timeout: Duration,
    request_timeout: Duration,
    shutdown: Arc<AtomicBool>,
    counters: Arc<Counters>,
    log_events: bool,
) {
    loop {
        match wait_for_request(&stream, idle_timeout, &shutdown) {
            WaitOutcome::Ready => {}
            WaitOutcome::IdleTimeout => {
                counters.idle_timeouts.fetch_add(1, Ordering::Relaxed);
                log_event(log_events, "closing idle connection after idle timeout");
                let _ = stream.shutdown(Shutdown::Both);
                return;
            }
            WaitOutcome::Shutdown => {
                let _ = stream.shutdown(Shutdown::Both);
                return;
            }
            WaitOutcome::Error(error) => {
                counters.io_errors.fetch_add(1, Ordering::Relaxed);
                log_event(log_events, &format!("connection wait failed: {error}"));
                let _ = stream.shutdown(Shutdown::Both);
                return;
            }
        }

        let read_deadline = Instant::now() + request_timeout;
        let request = {
            let mut reader = DeadlineReader {
                stream: &stream,
                deadline: read_deadline,
                shutdown: &shutdown,
            };
            match read_frame(&mut reader) {
                Ok(Some(request)) => request,
                Ok(None) => {
                    let _ = stream.shutdown(Shutdown::Both);
                    return;
                }
                Err(TransportError::Protocol(message)) => {
                    counters.protocol_errors.fetch_add(1, Ordering::Relaxed);
                    log_event(
                        log_events,
                        &format!("closing connection after control protocol error: {message}"),
                    );
                    let _ = stream.shutdown(Shutdown::Both);
                    return;
                }
                Err(TransportError::Io(error)) if error.kind() == io::ErrorKind::TimedOut => {
                    counters.request_timeouts.fetch_add(1, Ordering::Relaxed);
                    log_event(log_events, "closing connection after request read timeout");
                    let _ = stream.shutdown(Shutdown::Both);
                    return;
                }
                Err(TransportError::Io(_)) if shutdown.load(Ordering::SeqCst) => {
                    let _ = stream.shutdown(Shutdown::Both);
                    return;
                }
                Err(TransportError::Io(error)) => {
                    counters.io_errors.fetch_add(1, Ordering::Relaxed);
                    log_event(log_events, &format!("connection read failed: {error}"));
                    let _ = stream.shutdown(Shutdown::Both);
                    return;
                }
                Err(TransportError::Unavailable(message)) => {
                    counters.io_errors.fetch_add(1, Ordering::Relaxed);
                    log_event(log_events, &format!("transport unavailable: {message}"));
                    let _ = stream.shutdown(Shutdown::Both);
                    return;
                }
            }
        };

        let response = {
            let mut guard = service
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.handle_json(&request)
        };

        let write_deadline = Instant::now() + request_timeout;
        let mut writer = DeadlineWriter {
            stream: &stream,
            deadline: write_deadline,
            shutdown: &shutdown,
        };
        match write_frame(&mut writer, &response) {
            Ok(()) => {}
            Err(TransportError::Io(error)) if error.kind() == io::ErrorKind::TimedOut => {
                counters.request_timeouts.fetch_add(1, Ordering::Relaxed);
                log_event(
                    log_events,
                    "closing connection after response write timeout",
                );
                let _ = stream.shutdown(Shutdown::Both);
                return;
            }
            Err(TransportError::Io(_)) if shutdown.load(Ordering::SeqCst) => {
                let _ = stream.shutdown(Shutdown::Both);
                return;
            }
            Err(TransportError::Io(error)) => {
                counters.io_errors.fetch_add(1, Ordering::Relaxed);
                log_event(log_events, &format!("connection write failed: {error}"));
                let _ = stream.shutdown(Shutdown::Both);
                return;
            }
            Err(TransportError::Protocol(message) | TransportError::Unavailable(message)) => {
                counters.io_errors.fetch_add(1, Ordering::Relaxed);
                log_event(log_events, &format!("response framing failed: {message}"));
                let _ = stream.shutdown(Shutdown::Both);
                return;
            }
        }
    }
}

enum WaitOutcome {
    Ready,
    IdleTimeout,
    Shutdown,
    Error(io::Error),
}

fn wait_for_request(
    stream: &UnixStream,
    idle_timeout: Duration,
    shutdown: &AtomicBool,
) -> WaitOutcome {
    let deadline = Instant::now() + idle_timeout;
    loop {
        if shutdown.load(Ordering::SeqCst) {
            return WaitOutcome::Shutdown;
        }
        let now = Instant::now();
        if now >= deadline {
            return WaitOutcome::IdleTimeout;
        }
        let slice = (deadline - now).min(IO_SLICE);
        match wait_readable(stream, slice) {
            Ok(true) => return WaitOutcome::Ready,
            Ok(false) => {}
            Err(error) => return WaitOutcome::Error(error),
        }
    }
}

/// Read with one overall deadline and prompt shutdown detection.
struct DeadlineReader<'a> {
    stream: &'a UnixStream,
    deadline: Instant,
    shutdown: &'a AtomicBool,
}

impl Read for DeadlineReader<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        loop {
            if self.shutdown.load(Ordering::SeqCst) {
                return Err(io::Error::new(
                    io::ErrorKind::ConnectionAborted,
                    "service shutting down",
                ));
            }
            let now = Instant::now();
            if now >= self.deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "request read deadline exceeded",
                ));
            }
            // Never round a sub-millisecond remainder down to a zero timeval;
            // some platforms reject that with EINVAL.
            let slice = (self.deadline - now)
                .min(IO_SLICE)
                .max(Duration::from_millis(1));
            self.stream.set_read_timeout(Some(slice))?;
            let mut stream = self.stream;
            match stream.read(buffer) {
                Ok(count) => return Ok(count),
                Err(error)
                    if error.kind() == io::ErrorKind::WouldBlock
                        || error.kind() == io::ErrorKind::TimedOut => {}
                Err(error) => return Err(error),
            }
        }
    }
}

/// Write with one overall deadline and prompt shutdown detection.
struct DeadlineWriter<'a> {
    stream: &'a UnixStream,
    deadline: Instant,
    shutdown: &'a AtomicBool,
}

impl Write for DeadlineWriter<'_> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        loop {
            if self.shutdown.load(Ordering::SeqCst) {
                return Err(io::Error::new(
                    io::ErrorKind::ConnectionAborted,
                    "service shutting down",
                ));
            }
            let now = Instant::now();
            if now >= self.deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "response write deadline exceeded",
                ));
            }
            let slice = (self.deadline - now)
                .min(IO_SLICE)
                .max(Duration::from_millis(1));
            self.stream.set_write_timeout(Some(slice))?;
            let mut stream = self.stream;
            match stream.write(buffer) {
                Ok(count) => return Ok(count),
                Err(error)
                    if error.kind() == io::ErrorKind::WouldBlock
                        || error.kind() == io::ErrorKind::TimedOut => {}
                Err(error) => return Err(error),
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        let mut stream = self.stream;
        stream.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixListener;

    use crate::UnixClient;
    use crate::transport::ClientTransport;

    static NEXT_ID: AtomicU64 = AtomicU64::new(0);

    fn private_directory(label: &str) -> PathBuf {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let directory = std::env::temp_dir().join(format!(
            "openraid-daemon-unit-{}-{id}-{label}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&directory);
        fs::create_dir(&directory).expect("create directory");
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o700))
            .expect("chmod directory");
        directory
    }

    #[test]
    fn sanitize_log_text_strips_control_characters_and_bounds_length() {
        let raw = "bad\nrequest\r\x00 with \x1b[31m color";
        let clean = sanitize_log_text(raw, 64);
        assert!(!clean.chars().any(char::is_control));
        assert!(clean.starts_with("bad?request?? with ?[31m color"));
        assert!(clean.contains("color"));

        let long = "x".repeat(100);
        let bounded = sanitize_log_text(&long, 10);
        assert_eq!(bounded.chars().count(), 10);
        assert!(bounded.ends_with("..."));
        assert_eq!(sanitize_log_text("short", 10), "short");
        assert_eq!(sanitize_log_text("anything", 0), "");
    }

    #[test]
    fn accept_loop_continues_after_peer_rejection_and_stops_cleanly() {
        let directory = private_directory("reject");
        let listener_path = directory.join("client.sock");
        let listener = UnixListener::bind(&listener_path).expect("bind listener");
        fs::set_permissions(&listener_path, fs::Permissions::from_mode(0o600))
            .expect("chmod listener");

        let done = Arc::new(AtomicBool::new(false));
        let client_done = Arc::clone(&done);
        let client_path = listener_path.clone();
        let client = thread::spawn(move || {
            let mut transport = UnixClient::connect(&client_path).expect("connect");
            let response = transport
                .exchange(
                    "{\"id\":1,\"api\":{\"major\":1,\"minor\":0},\"method\":{\"type\":\"capabilities\"}}",
                )
                .expect("exchange");
            assert!(response.contains("\"ok\":true"), "response: {response}");
            client_done.store(true, Ordering::SeqCst);
        });
        let (server_stream, _) = listener.accept().expect("accept test client");

        let mut config = DaemonConfig::new(directory.join("daemon.sock"));
        config.log_events = false;
        config.idle_timeout = Duration::from_secs(2);
        config.request_timeout = Duration::from_secs(2);
        config.shutdown_grace = Duration::from_secs(2);
        config.max_connections = 4;
        let mut outcomes = VecDeque::from([
            AcceptOutcome::PeerRejected,
            AcceptOutcome::Timeout,
            AcceptOutcome::Connection(server_stream),
        ]);
        let service = Arc::new(Mutex::new(ControlService::new()));
        let shutdown = Arc::new(AtomicBool::new(false));
        let counters = Arc::new(Counters::default());
        let loop_shutdown = Arc::clone(&shutdown);
        let loop_done = Arc::clone(&done);
        let result = run_accept_loop(
            &config,
            service,
            Arc::clone(&shutdown),
            Arc::clone(&counters),
            move |_| {
                if let Some(outcome) = outcomes.pop_front() {
                    return Ok(outcome);
                }
                if loop_done.load(Ordering::SeqCst) {
                    loop_shutdown.store(true, Ordering::SeqCst);
                }
                Ok(AcceptOutcome::Timeout)
            },
        );
        result.expect("accept loop");
        client.join().expect("client thread");
        let stats = counters.snapshot();
        assert_eq!(stats.rejected, 1);
        assert_eq!(stats.accepted, 1);
        assert_eq!(stats.active_connections, 0);
        assert!(shutdown.load(Ordering::SeqCst));
        drop(listener);
        let _ = fs::remove_dir_all(&directory);
    }
}
