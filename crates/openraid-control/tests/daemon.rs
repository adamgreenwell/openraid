//! End-to-end tests for the Unix control daemon (`openraidd`).

#![cfg(all(unix, any(target_os = "linux", target_os = "macos")))]

use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::{Duration, Instant};

use openraid_control::daemon::{Daemon, DaemonConfig};
use openraid_control::{ControlClient, JobKindName, Method, ResultBody, UnixClient};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

struct TestDir {
    path: PathBuf,
}

impl TestDir {
    fn new(label: &str) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "openraid-daemon-{}-{id}-{label}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir(&path).expect("create test directory");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).expect("chmod test dir");
        Self { path }
    }

    fn socket(&self) -> PathBuf {
        self.path.join("control.sock")
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn wait_for_path(path: &Path) {
    for _ in 0..1000 {
        if path.exists() {
            return;
        }
        thread::sleep(Duration::from_millis(5));
    }
    panic!("path did not appear: {}", path.display());
}

fn connect_retry(path: &Path) -> ControlClient<UnixClient> {
    for _ in 0..1000 {
        if let Ok(transport) = UnixClient::connect(path) {
            return ControlClient::new(transport);
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("could not connect to {}", path.display());
}

fn base_config(dir: &TestDir) -> DaemonConfig {
    let mut config = DaemonConfig::new(dir.socket());
    config.max_connections = 4;
    config.idle_timeout = Duration::from_millis(600);
    config.request_timeout = Duration::from_millis(600);
    config.shutdown_grace = Duration::from_secs(2);
    config.log_events = false;
    config
}

fn wait_for_exit(child: &mut Child, timeout: Duration) -> ExitStatus {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait().expect("try_wait") {
            return status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("child did not exit within {timeout:?}");
        }
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn daemon_serves_concurrent_clients_from_one_shared_service() {
    let dir = TestDir::new("concurrent");
    let mut config = base_config(&dir);
    config.max_connections = 8;
    let daemon = Daemon::new(config).expect("daemon");
    let handle = daemon.handle();
    let server = thread::spawn(move || daemon.run());
    wait_for_path(&dir.socket());

    let barrier = Arc::new(Barrier::new(4));
    let mut clients = Vec::new();
    for index in 0..4u64 {
        let path = dir.socket();
        let barrier = Arc::clone(&barrier);
        clients.push(thread::spawn(move || {
            let mut client = connect_retry(&path);
            barrier.wait();
            for _ in 0..5 {
                let response = client.call(Method::Capabilities).expect("capabilities");
                assert!(response.ok, "capabilities failed: {:?}", response.error);
            }
            let created = client
                .call(Method::CreateJob {
                    array_uuid: format!("{:032x}", index + 1),
                    kind: JobKindName::Scrub,
                    total_units: 10,
                    throttle: None,
                    now_ms: 0,
                })
                .expect("create job");
            assert!(created.ok, "create failed: {:?}", created.error);
        }));
    }
    for client in clients {
        client.join().expect("client thread");
    }

    let mut client = connect_retry(&dir.socket());
    let listed = client.call(Method::ListJobs).expect("list jobs");
    assert!(listed.ok);
    match listed.result.expect("result") {
        ResultBody::Jobs { jobs } => assert_eq!(jobs.len(), 4, "all clients share one service"),
        other => panic!("unexpected result: {other:?}"),
    }

    handle.shutdown();
    server.join().expect("server thread").expect("daemon run");
    let stats = handle.stats();
    assert_eq!(stats.accepted, 5);
    assert_eq!(stats.rejected, 0);
    assert_eq!(stats.active_connections, 0);
    assert!(!dir.socket().exists(), "socket must be removed on shutdown");
}

#[test]
fn daemon_enforces_connection_limit_and_recovers() {
    let dir = TestDir::new("limit");
    let mut config = base_config(&dir);
    config.max_connections = 1;
    config.idle_timeout = Duration::from_secs(5);
    config.request_timeout = Duration::from_secs(2);
    let daemon = Daemon::new(config).expect("daemon");
    let handle = daemon.handle();
    let server = thread::spawn(move || daemon.run());
    wait_for_path(&dir.socket());

    let mut first = connect_retry(&dir.socket());
    assert!(first.call(Method::Capabilities).expect("first").ok);

    let second = UnixClient::connect(dir.socket()).expect("second connect");
    let mut second = ControlClient::new(second);
    let result = second.call(Method::Capabilities);
    assert!(
        result.is_err(),
        "connection over the limit must be closed: {result:?}"
    );
    drop(second);

    assert!(
        first
            .call(Method::Capabilities)
            .expect("first after limit")
            .ok,
        "the active connection must keep working"
    );
    drop(first);

    let mut recovered = false;
    for _ in 0..200 {
        if let Ok(transport) = UnixClient::connect(dir.socket()) {
            let mut client = ControlClient::new(transport);
            if client
                .call(Method::Capabilities)
                .map(|response| response.ok)
                .unwrap_or(false)
            {
                recovered = true;
                break;
            }
        }
        thread::sleep(Duration::from_millis(10));
    }
    assert!(
        recovered,
        "a slot must be released after the first client closes"
    );

    handle.shutdown();
    server.join().expect("server thread").expect("daemon run");
    let stats = handle.stats();
    assert!(
        stats.over_limit >= 1,
        "at least one connection was over the limit"
    );
    assert_eq!(stats.accepted, 2);
}

#[test]
fn daemon_closes_partial_request_after_request_timeout_and_keeps_serving() {
    let dir = TestDir::new("request-timeout");
    let mut config = base_config(&dir);
    config.request_timeout = Duration::from_millis(300);
    config.idle_timeout = Duration::from_secs(5);
    let daemon = Daemon::new(config).expect("daemon");
    let handle = daemon.handle();
    let server = thread::spawn(move || daemon.run());
    wait_for_path(&dir.socket());

    let mut raw = UnixStream::connect(dir.socket()).expect("raw connect");
    raw.write_all(&100u32.to_le_bytes()).expect("header");
    raw.write_all(b"abc").expect("partial payload");
    raw.flush().expect("flush");
    raw.set_read_timeout(Some(Duration::from_secs(5)))
        .expect("timeout");

    let started = Instant::now();
    let mut buffer = [0u8; 1];
    let read = raw.read(&mut buffer).expect("read closed connection");
    let elapsed = started.elapsed();
    assert_eq!(read, 0, "server must close the stalled connection");
    assert!(
        elapsed >= Duration::from_millis(150),
        "connection closed before the request deadline: {elapsed:?}"
    );
    assert!(
        elapsed < Duration::from_secs(3),
        "connection did not close promptly: {elapsed:?}"
    );
    drop(raw);

    let mut client = connect_retry(&dir.socket());
    assert!(
        client.call(Method::Capabilities).expect("capabilities").ok,
        "daemon must keep serving after a request timeout"
    );

    handle.shutdown();
    server.join().expect("server thread").expect("daemon run");
    assert_eq!(handle.stats().request_timeouts, 1);
}

#[test]
fn daemon_closes_idle_connection_and_keeps_serving() {
    let dir = TestDir::new("idle");
    let mut config = base_config(&dir);
    config.idle_timeout = Duration::from_millis(200);
    config.request_timeout = Duration::from_secs(2);
    let daemon = Daemon::new(config).expect("daemon");
    let handle = daemon.handle();
    let server = thread::spawn(move || daemon.run());
    wait_for_path(&dir.socket());

    let mut raw = UnixStream::connect(dir.socket()).expect("raw connect");
    raw.set_read_timeout(Some(Duration::from_secs(3)))
        .expect("timeout");
    let started = Instant::now();
    let mut buffer = [0u8; 1];
    let read = raw.read(&mut buffer).expect("read closed connection");
    let elapsed = started.elapsed();
    assert_eq!(read, 0, "server must close the idle connection");
    assert!(
        elapsed >= Duration::from_millis(120),
        "idle connection closed too early: {elapsed:?}"
    );
    assert!(
        elapsed < Duration::from_secs(2),
        "idle connection did not close promptly: {elapsed:?}"
    );
    drop(raw);

    let mut client = connect_retry(&dir.socket());
    assert!(
        client.call(Method::Capabilities).expect("capabilities").ok,
        "daemon must keep serving after an idle timeout"
    );

    handle.shutdown();
    server.join().expect("server thread").expect("daemon run");
    assert_eq!(handle.stats().idle_timeouts, 1);
}

#[test]
fn daemon_closes_invalid_frame_and_keeps_serving() {
    let dir = TestDir::new("protocol-error");
    let config = base_config(&dir);
    let daemon = Daemon::new(config).expect("daemon");
    let handle = daemon.handle();
    let server = thread::spawn(move || daemon.run());
    wait_for_path(&dir.socket());

    let mut raw = UnixStream::connect(dir.socket()).expect("raw connect");
    raw.write_all(&u32::MAX.to_le_bytes()).expect("bad length");
    raw.flush().expect("flush");
    raw.set_read_timeout(Some(Duration::from_secs(3)))
        .expect("timeout");
    let mut buffer = [0u8; 1];
    assert_eq!(
        raw.read(&mut buffer).expect("read closed connection"),
        0,
        "an oversized frame must close the connection without a response"
    );
    drop(raw);

    let mut client = connect_retry(&dir.socket());
    assert!(
        client.call(Method::Capabilities).expect("capabilities").ok,
        "daemon must keep serving after a protocol error"
    );

    handle.shutdown();
    server.join().expect("server thread").expect("daemon run");
    assert_eq!(handle.stats().protocol_errors, 1);
}

#[test]
fn daemon_refuses_to_bind_in_a_shared_directory() {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let shared = std::env::temp_dir().join(format!(
        "openraid-daemon-shared-{}-{id}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&shared);
    fs::create_dir(&shared).expect("create shared directory");
    fs::set_permissions(&shared, fs::Permissions::from_mode(0o755)).expect("chmod shared dir");

    let mut config = DaemonConfig::new(shared.join("control.sock"));
    config.log_events = false;
    let daemon = Daemon::new(config).expect("config");
    let error = daemon.run().expect_err("shared directory must be refused");
    assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
    assert!(!shared.join("control.sock").exists());
    let _ = fs::remove_dir_all(&shared);
}

#[test]
fn daemon_refuses_to_steal_a_live_socket() {
    let dir = TestDir::new("live-socket");
    let config = base_config(&dir);
    let daemon = Daemon::new(config.clone()).expect("daemon");
    let handle = daemon.handle();
    let server = thread::spawn(move || daemon.run());
    wait_for_path(&dir.socket());

    let second = Daemon::new(config).expect("second daemon");
    let error = second
        .run()
        .expect_err("a live socket must not be replaced");
    assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);

    let mut client = connect_retry(&dir.socket());
    assert!(
        client.call(Method::Capabilities).expect("capabilities").ok,
        "the original daemon must keep serving"
    );

    handle.shutdown();
    server.join().expect("server thread").expect("daemon run");
}

#[test]
fn daemon_replaces_a_stale_socket_file() {
    let dir = TestDir::new("stale-socket");
    let socket = dir.socket();
    {
        let listener = std::os::unix::net::UnixListener::bind(&socket).expect("bind stale socket");
        drop(listener);
    }
    assert!(
        socket.exists(),
        "dropping a listener leaves the socket path"
    );

    let daemon = Daemon::new(base_config(&dir)).expect("daemon");
    let handle = daemon.handle();
    let mut server = Some(thread::spawn(move || daemon.run()));
    let mut connected = None;
    for _ in 0..1000 {
        if server.as_ref().is_some_and(|handle| handle.is_finished()) {
            let result = server
                .take()
                .expect("handle")
                .join()
                .expect("server thread");
            panic!("daemon exited before serving: {result:?}");
        }
        if let Ok(transport) = UnixClient::connect(&socket) {
            connected = Some(ControlClient::new(transport));
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    let mut client = connected.expect("connect");
    assert!(client.call(Method::Capabilities).expect("capabilities").ok);

    handle.shutdown();
    server
        .take()
        .expect("handle")
        .join()
        .expect("server thread")
        .expect("daemon run");
    assert!(!socket.exists());
}

#[test]
fn daemon_creates_private_parent_directory_and_removes_socket() {
    let dir = TestDir::new("parent");
    let run_dir = dir.path.join("run");
    let socket = run_dir.join("control.sock");
    let mut config = DaemonConfig::new(&socket);
    config.log_events = false;
    let daemon = Daemon::new(config).expect("daemon");
    let handle = daemon.handle();
    let server = thread::spawn(move || daemon.run());
    wait_for_path(&socket);

    let directory_mode = fs::metadata(&run_dir)
        .expect("run directory metadata")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(directory_mode, 0o700);
    let socket_mode = fs::metadata(&socket)
        .expect("socket metadata")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(socket_mode, 0o600);

    let mut client = connect_retry(&socket);
    assert!(client.call(Method::Capabilities).expect("capabilities").ok);

    handle.shutdown();
    server.join().expect("server thread").expect("daemon run");
    assert!(!socket.exists(), "socket must be removed on shutdown");
}

#[test]
fn openraidd_binary_serves_openraidctl_and_shuts_down_on_sigterm() {
    let dir = TestDir::new("binary");
    let socket = dir.socket();
    let mut child = Command::new(env!("CARGO_BIN_EXE_openraidd"))
        .arg("--socket")
        .arg(&socket)
        .args([
            "--max-connections",
            "4",
            "--idle-timeout-ms",
            "5000",
            "--request-timeout-ms",
            "2000",
            "--shutdown-grace-ms",
            "1000",
            "--quiet",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn openraidd");
    wait_for_path(&socket);

    let capabilities = Command::new(env!("CARGO_BIN_EXE_openraidctl"))
        .arg("--json")
        .arg("--socket")
        .arg(&socket)
        .arg("capabilities")
        .output()
        .expect("run openraidctl");
    assert!(
        capabilities.status.success(),
        "capabilities failed: {}",
        String::from_utf8_lossy(&capabilities.stderr)
    );
    let value: serde_json::Value =
        serde_json::from_slice(&capabilities.stdout).expect("capabilities JSON");
    assert_eq!(value["ok"], true);
    assert_eq!(
        value["result"]["capabilities"]["protocol"],
        "openraid-control"
    );

    let created = Command::new(env!("CARGO_BIN_EXE_openraidctl"))
        .args(["--json", "--socket"])
        .arg(&socket)
        .args([
            "job",
            "create",
            "--array-uuid",
            "01010101010101010101010101010101",
            "--kind",
            "scrub",
            "--total-units",
            "10",
        ])
        .output()
        .expect("create job");
    assert!(
        created.status.success(),
        "job create failed: {}",
        String::from_utf8_lossy(&created.stderr)
    );

    let listed = Command::new(env!("CARGO_BIN_EXE_openraidctl"))
        .args(["--json", "--socket"])
        .arg(&socket)
        .args(["job", "list"])
        .output()
        .expect("list jobs");
    assert!(
        listed.status.success(),
        "job list failed: {}",
        String::from_utf8_lossy(&listed.stderr)
    );
    let list_value: serde_json::Value = serde_json::from_slice(&listed.stdout).expect("list JSON");
    assert_eq!(
        list_value["result"]["jobs"]
            .as_array()
            .expect("jobs array")
            .len(),
        1
    );

    assert_eq!(
        unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGTERM) },
        0,
        "send SIGTERM"
    );
    let status = wait_for_exit(&mut child, Duration::from_secs(5));
    assert!(status.success(), "daemon exit status: {status:?}");
    assert!(
        !socket.exists(),
        "socket must be removed after a graceful shutdown"
    );

    // A fresh daemon can bind the same directory immediately.
    let mut second = Command::new(env!("CARGO_BIN_EXE_openraidd"))
        .arg("--socket")
        .arg(&socket)
        .args(["--quiet", "--shutdown-grace-ms", "500"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn second openraidd");
    wait_for_path(&socket);
    let mut client = connect_retry(&socket);
    assert!(client.call(Method::Capabilities).expect("capabilities").ok);
    drop(client);
    assert_eq!(
        unsafe { libc::kill(second.id() as libc::pid_t, libc::SIGTERM) },
        0,
        "send SIGTERM to second daemon"
    );
    let status = wait_for_exit(&mut second, Duration::from_secs(5));
    assert!(status.success(), "second daemon exit status: {status:?}");
    assert!(!socket.exists());
}

#[test]
fn openraidd_binary_reports_usage_errors() {
    let output = Command::new(env!("CARGO_BIN_EXE_openraidd"))
        .args(["--socket", "/tmp/ignored.sock", "--max-connections", "0"])
        .output()
        .expect("run openraidd");
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("--max-connections"));

    let output = Command::new(env!("CARGO_BIN_EXE_openraidd"))
        .arg("--unknown-option")
        .output()
        .expect("run openraidd");
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("unknown option"));
}
