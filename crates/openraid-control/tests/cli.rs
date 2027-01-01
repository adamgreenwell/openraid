//! End-to-end tests for the `openraidctl` binary.
//!
//! Each test starts a real Unix-domain socket server backed by a persistent
//! `ControlService` and runs the compiled binary against it, so framing,
//! transport authentication, argument parsing, output, and exit codes are
//! exercised together.

#![cfg(all(unix, any(target_os = "linux", target_os = "macos")))]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::Duration;

use openraid_control::{ControlService, ServeOutcome, UnixServer};
use serde_json::Value;

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

const BIN: &str = env!("CARGO_BIN_EXE_openraidctl");

fn socket_path(label: &str) -> PathBuf {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "openraidctl-{}-{id}-{label}.sock",
        std::process::id()
    ))
}

fn wait_for_path(path: &Path) {
    for _ in 0..400 {
        if path.exists() {
            return;
        }
        thread::sleep(Duration::from_millis(5));
    }
    panic!("socket path did not appear: {}", path.display());
}

/// Start a server that accepts `connections` sequential CLI connections while
/// keeping one persistent service state.
fn spawn_server(path: PathBuf, connections: usize) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let mut server = UnixServer::bind(&path).expect("bind");
        let mut service = ControlService::new();
        for _ in 0..connections {
            match server.serve_one(&mut service).expect("serve") {
                ServeOutcome::Served => {}
                other => panic!("unexpected serve outcome: {other:?}"),
            }
        }
    })
}

fn run(args: &[&str]) -> Output {
    Command::new(BIN)
        .args(args)
        .output()
        .expect("run openraidctl")
}

fn run_json(path: &Path, extra: &[&str]) -> Value {
    let mut args: Vec<&str> = vec!["--json", "--socket"];
    let path_text = path.to_str().expect("socket path");
    args.push(path_text);
    args.extend_from_slice(extra);
    let output = run(&args);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("valid JSON response")
}

#[test]
fn capabilities_json_reports_job_only_surface() {
    let path = socket_path("capabilities");
    let handle = spawn_server(path.clone(), 1);
    wait_for_path(&path);

    let json = run_json(&path, &["capabilities"]);
    assert_eq!(json["id"], 1);
    assert_eq!(json["ok"], true);
    assert_eq!(json["result"]["type"], "capabilities");
    let capabilities = &json["result"]["capabilities"];
    assert_eq!(capabilities["protocol"], "openraid-control");
    assert_eq!(capabilities["api_major"], 1);
    assert_eq!(capabilities["api_minor"], 0);
    assert_eq!(capabilities["plan_apply"], false);
    assert_eq!(capabilities["inspection"], false);
    assert_eq!(capabilities["event_stream"], true);
    let kinds = capabilities["job_kinds"].as_array().expect("job kinds");
    assert!(kinds.contains(&Value::String("scrub".to_string())));
    assert!(kinds.contains(&Value::String("quick_zero".to_string())));

    handle.join().expect("server thread");
}

#[test]
fn job_and_event_lifecycle_commands_round_trip() {
    let path = socket_path("lifecycle");
    let handle = spawn_server(path.clone(), 8);
    wait_for_path(&path);

    let uuid = "01010101010101010101010101010101";
    let created = run_json(
        &path,
        &[
            "--now-ms",
            "0",
            "job",
            "create",
            "--array-uuid",
            uuid,
            "--kind",
            "scrub",
            "--total-units",
            "50",
        ],
    );
    assert_eq!(created["ok"], true);
    assert_eq!(created["result"]["type"], "job");
    assert_eq!(created["result"]["job"]["id"], 1);
    assert_eq!(created["result"]["job"]["state"]["state"], "queued");

    let started = run_json(&path, &["--now-ms", "1", "job", "start", "1"]);
    assert_eq!(started["ok"], true);
    assert_eq!(started["result"]["job"]["state"]["state"], "running");

    let progress = run_json(
        &path,
        &[
            "--now-ms",
            "2",
            "job",
            "report-progress",
            "1",
            "--completed-units",
            "10",
        ],
    );
    assert_eq!(progress["ok"], true);
    assert_eq!(progress["result"]["job"]["completed_units"], 10);

    let budget = run_json(&path, &["--now-ms", "3", "job", "available-budget", "1"]);
    assert_eq!(budget["ok"], true);
    assert_eq!(budget["result"]["type"], "budget");
    assert!(budget["result"]["allowed_units"].as_u64().is_some());

    let listed = run_json(&path, &["job", "list"]);
    assert_eq!(listed["ok"], true);
    assert_eq!(listed["result"]["type"], "jobs");
    assert_eq!(listed["result"]["jobs"].as_array().expect("jobs").len(), 1);

    let events = run_json(&path, &["events", "--after-sequence", "0", "--limit", "1"]);
    assert_eq!(events["ok"], true);
    assert_eq!(events["result"]["type"], "events");
    let event_page = events["result"]["events"].as_array().expect("events");
    assert_eq!(event_page.len(), 1);
    assert_eq!(events["result"]["has_more"], true);
    assert_eq!(
        events["result"]["next_after_sequence"],
        event_page[0]["sequence"]
    );

    let paused = run_json(&path, &["--now-ms", "4", "job", "pause", "1"]);
    assert_eq!(paused["ok"], true);
    assert_eq!(paused["result"]["job"]["state"]["state"], "paused");

    let resumed = run_json(&path, &["--now-ms", "5", "job", "resume", "1"]);
    assert_eq!(resumed["ok"], true);
    assert_eq!(resumed["result"]["job"]["state"]["state"], "running");

    handle.join().expect("server thread");
}

#[test]
fn human_output_summarizes_jobs_and_tolerates_throttle() {
    let path = socket_path("human");
    let handle = spawn_server(path.clone(), 1);
    wait_for_path(&path);

    let output = run(&[
        "--socket",
        path.to_str().expect("socket path"),
        "--now-ms",
        "0",
        "job",
        "create",
        "--array-uuid",
        "02020202020202020202020202020202",
        "--kind",
        "rebuild",
        "--total-units",
        "20",
        "--throttle-rate",
        "5",
        "--throttle-burst",
        "10",
    ]);
    assert_eq!(output.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("job 1: rebuild"), "stdout: {stdout}");
    assert!(stdout.contains("state=queued"), "stdout: {stdout}");
    assert!(stdout.contains("throttle=5/s burst=10"), "stdout: {stdout}");

    handle.join().expect("server thread");
}

#[test]
fn failed_job_and_api_error_exit_codes() {
    let path = socket_path("errors");
    let handle = spawn_server(path.clone(), 4);
    wait_for_path(&path);

    let created = run_json(
        &path,
        &[
            "--now-ms",
            "0",
            "job",
            "create",
            "--array-uuid",
            "03030303030303030303030303030303",
            "--kind",
            "certify",
            "--total-units",
            "5",
        ],
    );
    assert_eq!(created["ok"], true);

    let failed = run_json(
        &path,
        &[
            "--now-ms",
            "1",
            "job",
            "fail",
            "1",
            "--reason",
            "media error",
        ],
    );
    assert_eq!(failed["ok"], true);
    assert_eq!(failed["result"]["job"]["state"]["state"], "failed");
    assert_eq!(failed["result"]["job"]["state"]["reason"], "media error");

    let missing_json = run(&[
        "--json",
        "--socket",
        path.to_str().expect("socket path"),
        "job",
        "get",
        "99",
    ]);
    assert_eq!(missing_json.status.code(), Some(5));
    let value: Value = serde_json::from_slice(&missing_json.stdout).expect("json error body");
    assert_eq!(value["ok"], false);
    assert_eq!(value["error"]["code"], "not_found");
    assert!(
        value["error"]["message"]
            .as_str()
            .expect("message")
            .contains("99")
    );

    let missing_human = run(&[
        "--socket",
        path.to_str().expect("socket path"),
        "job",
        "get",
        "99",
    ]);
    assert_eq!(missing_human.status.code(), Some(5));
    let stderr = String::from_utf8_lossy(&missing_human.stderr);
    assert!(stderr.contains("error not_found"), "stderr: {stderr}");

    handle.join().expect("server thread");
}

#[test]
fn usage_transport_and_completion_exit_codes() {
    // Usage errors happen before any connection attempt.
    let no_command = run(&[]);
    assert_eq!(no_command.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&no_command.stderr).contains("missing command"));

    let unknown = run(&["frobnicate"]);
    assert_eq!(unknown.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&unknown.stderr).contains("unknown command"));

    let bad_clock = run(&["--now-ms", "not-a-number", "capabilities"]);
    assert_eq!(bad_clock.status.code(), Some(2));

    let wrong_endpoint = run(&[
        "--socket",
        "/tmp/does-not-exist-openraid.sock",
        "capabilities",
    ]);
    assert_eq!(wrong_endpoint.status.code(), Some(3));
    assert!(
        String::from_utf8_lossy(&wrong_endpoint.stderr).contains("cannot connect"),
        "stderr: {}",
        String::from_utf8_lossy(&wrong_endpoint.stderr)
    );

    // `--pipe` is Windows-only; on Unix it is a usage error.
    let pipe_on_unix = run(&["--pipe", "openraid", "capabilities"]);
    assert_eq!(pipe_on_unix.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&pipe_on_unix.stderr).contains("--pipe"));

    let bash = run(&["completions", "bash"]);
    assert_eq!(bash.status.code(), Some(0));
    let bash_text = String::from_utf8_lossy(&bash.stdout);
    assert!(bash_text.contains("complete -F _openraidctl openraidctl"));
    assert!(bash_text.contains("report-progress"));

    let zsh = run(&["completions", "zsh"]);
    assert_eq!(zsh.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&zsh.stdout).contains("#compdef openraidctl"));

    let fish = run(&["completions", "fish"]);
    assert_eq!(fish.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&fish.stdout).contains("complete -c openraidctl"));

    let bad_shell = run(&["completions", "powershell"]);
    assert_eq!(bad_shell.status.code(), Some(2));

    let help = run(&["--help"]);
    assert_eq!(help.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&help.stdout).contains("Exit codes:"));
}

#[test]
fn socket_path_can_come_from_environment() {
    let path = socket_path("env");
    let handle = spawn_server(path.clone(), 1);
    wait_for_path(&path);

    let output = Command::new(BIN)
        .env("OPENRAID_CONTROL_SOCKET", &path)
        .arg("capabilities")
        .output()
        .expect("run openraidctl");
    assert_eq!(output.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("protocol: openraid-control 1.0"),
        "stdout: {stdout}"
    );
    assert!(stdout.contains("plan/apply: false"), "stdout: {stdout}");

    handle.join().expect("server thread");
}

#[test]
fn throttle_flags_must_be_paired() {
    let output = run(&[
        "--socket",
        "/tmp/unused-openraid.sock",
        "--now-ms",
        "0",
        "job",
        "create",
        "--array-uuid",
        "04040404040404040404040404040404",
        "--kind",
        "zero",
        "--total-units",
        "1",
        "--throttle-rate",
        "10",
    ]);
    assert_eq!(output.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("--throttle-rate and --throttle-burst"),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}
