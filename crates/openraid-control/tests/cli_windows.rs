//! End-to-end tests for the `openraidctl` binary on Windows named pipes.

#![cfg(windows)]

use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::Duration;

use openraid_control::{ControlService, ServeOutcome, WindowsServer};
use serde_json::Value;

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

const BIN: &str = env!("CARGO_BIN_EXE_openraidctl");

fn pipe_name() -> String {
    format!(
        "openraidctl-cli-{}-{}",
        std::process::id(),
        NEXT_ID.fetch_add(1, Ordering::Relaxed)
    )
}

fn run_json_retry(name: &str, extra: &[&str]) -> Value {
    let mut last_error = String::new();
    for _ in 0..200 {
        let output = Command::new(BIN)
            .args(["--json", "--pipe", name])
            .args(extra)
            .output()
            .expect("run openraidctl");
        if output.status.code() == Some(0) {
            return serde_json::from_slice(&output.stdout).expect("valid JSON response");
        }
        if output.status.code() != Some(3) {
            panic!(
                "unexpected exit {:?}: {}",
                output.status.code(),
                String::from_utf8_lossy(&output.stderr)
            );
        }
        last_error = String::from_utf8_lossy(&output.stderr).to_string();
        thread::sleep(Duration::from_millis(50));
    }
    panic!("could not connect to named pipe {name}: {last_error}");
}

#[test]
fn windows_cli_capabilities_and_job_lifecycle_over_named_pipe() {
    let name = pipe_name();
    let server_name = name.clone();
    let handle = thread::spawn(move || {
        let mut server = WindowsServer::new(&server_name).expect("server");
        let mut service = ControlService::new();
        for _ in 0..3 {
            assert_eq!(
                server.serve_one(&mut service).expect("serve"),
                ServeOutcome::Served
            );
        }
    });

    let capabilities = run_json_retry(&name, &["capabilities"]);
    assert_eq!(capabilities["ok"], true);
    assert_eq!(
        capabilities["result"]["capabilities"]["protocol"],
        "openraid-control"
    );
    assert_eq!(capabilities["result"]["capabilities"]["plan_apply"], false);

    let created = run_json_retry(
        &name,
        &[
            "--now-ms",
            "0",
            "job",
            "create",
            "--array-uuid",
            "05050505050505050505050505050505",
            "--kind",
            "scrub",
            "--total-units",
            "5",
        ],
    );
    assert_eq!(created["ok"], true);
    assert_eq!(created["result"]["job"]["id"], 1);
    assert_eq!(created["result"]["job"]["state"]["state"], "queued");

    let listed = run_json_retry(&name, &["job", "list"]);
    assert_eq!(listed["ok"], true);
    assert_eq!(listed["result"]["type"], "jobs");
    assert_eq!(listed["result"]["jobs"].as_array().expect("jobs").len(), 1);

    handle.join().expect("server thread");
}

#[test]
fn windows_cli_rejects_unix_socket_option() {
    let output = Command::new(BIN)
        .args(["--socket", "/tmp/control.sock", "capabilities"])
        .output()
        .expect("run openraidctl");
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("--socket"));
}
