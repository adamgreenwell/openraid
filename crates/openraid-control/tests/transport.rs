use std::io::Cursor;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use openraid_control::{
    ApiVersion, ClientError, ClientTransport, ControlClient, ControlError, ControlService,
    ErrorCode, InProcessTransport, JobKindName, JobStateView, MAX_FRAME_BYTES, Method, Response,
    ResultBody, TransportError, encode_frame, read_frame, write_frame,
};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

fn job_view(response: &Response) -> &openraid_control::JobView {
    assert!(response.ok, "unexpected error: {:?}", response.error);
    match response.result.as_ref().expect("result") {
        ResultBody::Job { job } => job,
        other => panic!("expected job, got {other:?}"),
    }
}

#[test]
fn frames_roundtrip_and_reject_invalid_lengths_or_payloads() {
    let frame = encode_frame("{\"hello\":\"world\"}").expect("encode");
    assert_eq!(
        u32::from_le_bytes(frame[..4].try_into().expect("header")) as usize,
        frame.len() - 4
    );
    let mut reader = Cursor::new(frame.clone());
    assert_eq!(
        read_frame(&mut reader).expect("read"),
        Some("{\"hello\":\"world\"}".to_string())
    );
    assert_eq!(read_frame(&mut reader).expect("eof"), None);

    let mut output = Vec::new();
    write_frame(&mut output, "drop-bear").expect("write");
    assert_eq!(
        read_frame(&mut Cursor::new(output)).expect("read"),
        Some("drop-bear".to_string())
    );

    assert_eq!(
        read_frame(&mut Cursor::new(Vec::new())).expect("empty"),
        None
    );
    assert!(matches!(
        read_frame(&mut Cursor::new(vec![1u8, 0])),
        Err(TransportError::Protocol(_))
    ));
    let mut zero = 0u32.to_le_bytes().to_vec();
    zero.extend_from_slice(b"x");
    assert!(matches!(
        read_frame(&mut Cursor::new(zero)),
        Err(TransportError::Protocol(_))
    ));
    let mut too_big = ((MAX_FRAME_BYTES + 1) as u32).to_le_bytes().to_vec();
    too_big.push(0);
    assert!(matches!(
        read_frame(&mut Cursor::new(too_big)),
        Err(TransportError::Protocol(_))
    ));
    let mut bad_utf8 = 1u32.to_le_bytes().to_vec();
    bad_utf8.push(0xFF);
    assert!(matches!(
        read_frame(&mut Cursor::new(bad_utf8)),
        Err(TransportError::Protocol(_))
    ));
    assert!(matches!(encode_frame(""), Err(TransportError::Protocol(_))));

    // A truncated payload after a valid header is an I/O error.
    let mut truncated = 10u32.to_le_bytes().to_vec();
    truncated.extend_from_slice(b"short");
    assert!(matches!(
        read_frame(&mut Cursor::new(truncated)),
        Err(TransportError::Io(_))
    ));
}

#[test]
fn in_process_client_exercises_typed_methods() {
    let service = Arc::new(Mutex::new(ControlService::new()));
    let transport = InProcessTransport::new(Arc::clone(&service));
    let mut client = ControlClient::new(transport);
    let capabilities = client.call(Method::Capabilities).expect("capabilities");
    assert_eq!(capabilities.id, 1);
    assert!(capabilities.ok);
    let created = client
        .call(Method::CreateJob {
            array_uuid: "01010101010101010101010101010101".to_string(),
            kind: JobKindName::Scrub,
            total_units: 50,
            throttle: None,
            now_ms: 0,
        })
        .expect("create");
    assert_eq!(created.id, 2);
    let job = job_view(&created);
    assert_eq!(job.id, 1);
    assert_eq!(job.state, JobStateView::Queued);
    let started = client
        .call(Method::StartJob { job: 1, now_ms: 1 })
        .expect("start");
    assert_eq!(job_view(&started).state, JobStateView::Running);
    let progress = client
        .call(Method::ReportProgress {
            job: 1,
            completed_units: 10,
            now_ms: 2,
        })
        .expect("progress");
    assert_eq!(job_view(&progress).completed_units, 10);
    let missing = client
        .call(Method::GetJob { job: 99 })
        .expect("missing job response");
    assert!(!missing.ok);
    assert_eq!(missing.error.expect("error").code, ErrorCode::NotFound);
    assert_eq!(missing.id, 5);
}

#[test]
fn client_rejects_mismatched_response_ids_and_bad_json() {
    struct StaticTransport {
        response: String,
    }
    impl ClientTransport for StaticTransport {
        fn exchange(&mut self, _request_json: &str) -> Result<String, TransportError> {
            Ok(self.response.clone())
        }
    }
    let response = Response {
        id: 99,
        api: ApiVersion::CURRENT,
        ok: true,
        result: None,
        error: None,
    };
    let mut client = ControlClient::new(StaticTransport {
        response: serde_json::to_string(&response).expect("json"),
    });
    assert!(matches!(
        client.call(Method::Capabilities),
        Err(ClientError::Protocol(_))
    ));
    let mut client = ControlClient::new(StaticTransport {
        response: "not json".to_string(),
    });
    assert!(matches!(
        client.call(Method::Capabilities),
        Err(ClientError::Protocol(_))
    ));
    let mut client = ControlClient::new(StaticTransport {
        response: serde_json::to_string(&Response {
            id: 1,
            api: ApiVersion::CURRENT,
            ok: false,
            result: None,
            error: Some(ControlError {
                code: ErrorCode::Internal,
                message: "x".to_string(),
            }),
        })
        .expect("json"),
    });
    // Faults of the server are returned as valid error responses, not as
    // client transport errors.
    let response = client.call(Method::Capabilities).expect("response");
    assert!(!response.ok);
    assert_eq!(response.error.expect("error").code, ErrorCode::Internal);
}

#[cfg(all(unix, any(target_os = "linux", target_os = "macos")))]
mod unix_transport {
    use super::*;
    use openraid_control::{ServeOutcome, UnixClient, UnixServer};
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};

    fn socket_path(label: &str) -> PathBuf {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "openraid-control-{}-{id}-{label}.sock",
            std::process::id()
        ))
    }

    fn wait_for_path(path: &Path) {
        for _ in 0..200 {
            if path.exists() {
                return;
            }
            thread::sleep(Duration::from_millis(5));
        }
        panic!("socket path did not appear: {}", path.display());
    }

    #[test]
    fn unix_socket_serves_authenticated_client_and_limits_permissions() {
        let path = socket_path("serve");
        let _ = fs::remove_file(&path);
        let server_path = path.clone();
        let handle = thread::spawn(move || {
            let mut server = UnixServer::bind(&server_path).expect("bind");
            let mut service = ControlService::new();
            let outcome = server.serve_one(&mut service).expect("serve");
            (outcome, server.allowed_uid())
        });
        wait_for_path(&path);
        let mode = fs::metadata(&path).expect("metadata").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);

        let client = UnixClient::connect(&path).expect("connect");
        let mut client = ControlClient::new(client);
        let capabilities = client.call(Method::Capabilities).expect("capabilities");
        assert!(capabilities.ok);
        let created = client
            .call(Method::CreateJob {
                array_uuid: "02020202020202020202020202020202".to_string(),
                kind: JobKindName::Rebuild,
                total_units: 20,
                throttle: None,
                now_ms: 0,
            })
            .expect("create");
        assert_eq!(job_view(&created).state, JobStateView::Queued);
        let started = client
            .call(Method::StartJob { job: 1, now_ms: 1 })
            .expect("start");
        assert_eq!(job_view(&started).state, JobStateView::Running);
        drop(client);

        let (outcome, allowed_uid) = handle.join().expect("join");
        assert_eq!(outcome, ServeOutcome::Served);
        assert_eq!(allowed_uid, unsafe { libc::geteuid() });
        assert!(!path.exists());
    }

    #[test]
    fn unix_socket_rejects_peer_with_wrong_uid() {
        let path = socket_path("reject");
        let _ = fs::remove_file(&path);
        let server_path = path.clone();
        let handle = thread::spawn(move || {
            let mut server = UnixServer::bind(&server_path).expect("bind");
            server.set_allowed_uid(u32::MAX);
            let mut service = ControlService::new();
            server.serve_one(&mut service).expect("serve")
        });
        wait_for_path(&path);
        let mut client = UnixClient::connect(&path).expect("connect");
        let result = client.exchange(
            "{\"id\":1,\"api\":{\"major\":1,\"minor\":0},\"method\":{\"type\":\"capabilities\"}}",
        );
        assert!(result.is_err());
        assert_eq!(handle.join().expect("join"), ServeOutcome::PeerRejected);
    }

    #[test]
    fn unix_server_refuses_to_replace_non_socket_paths() {
        let path = socket_path("regular");
        fs::write(&path, b"not a socket").expect("write");
        assert!(UnixServer::bind(&path).is_err());
        assert_eq!(fs::read(&path).expect("read"), b"not a socket");
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn unix_bind_new_refuses_an_existing_socket() {
        let path = socket_path("bind-new");
        let _ = fs::remove_file(&path);
        let first = UnixServer::bind(&path).expect("bind first");
        let error = UnixServer::bind_new(&path).expect_err("bind_new must not replace a socket");
        assert_eq!(error.kind(), std::io::ErrorKind::AddrInUse);
        assert!(path.exists(), "the existing socket must remain");
        drop(first);
        assert!(!path.exists(), "drop removes the original socket");
    }

    #[test]
    fn unix_private_socket_directory_is_created_with_mode_0700() {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let directory =
            std::env::temp_dir().join(format!("openraid-private-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&directory);
        let socket = directory.join("control.sock");

        {
            let server = UnixServer::bind_private(&socket).expect("bind private");
            assert_eq!(server.path(), socket.as_path());
            let directory_mode = fs::metadata(&directory)
                .expect("directory metadata")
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
        }
        assert!(!socket.exists(), "drop removes the socket");
        let _ = fs::remove_dir_all(&directory);
    }

    #[test]
    fn unix_private_socket_directory_refuses_shared_or_symlinked_paths() {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let shared =
            std::env::temp_dir().join(format!("openraid-shared-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&shared);
        fs::create_dir(&shared).expect("create shared dir");
        fs::set_permissions(&shared, fs::Permissions::from_mode(0o755)).expect("chmod shared dir");
        let error = UnixServer::bind_private(shared.join("control.sock"))
            .expect_err("shared directory must be refused");
        assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
        assert!(!shared.join("control.sock").exists());
        let _ = fs::remove_dir_all(&shared);

        let target =
            std::env::temp_dir().join(format!("openraid-target-{}-{id}", std::process::id()));
        let link = std::env::temp_dir().join(format!("openraid-link-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&target);
        let _ = fs::remove_file(&link);
        fs::create_dir(&target).expect("create target dir");
        fs::set_permissions(&target, fs::Permissions::from_mode(0o700)).expect("chmod target dir");
        std::os::unix::fs::symlink(&target, &link).expect("symlink");
        let error = UnixServer::bind_private(link.join("control.sock"))
            .expect_err("symlinked directory must be refused");
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
        let _ = fs::remove_file(&link);
        let _ = fs::remove_dir_all(&target);
    }

    #[test]
    fn unix_client_refuses_insecure_or_non_socket_endpoints() {
        let path = socket_path("insecure-client");
        let _ = fs::remove_file(&path);
        let listener = std::os::unix::net::UnixListener::bind(&path).expect("bind raw socket");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o666)).expect("chmod raw socket");
        let error =
            UnixClient::connect(&path).expect_err("world-accessible socket must be refused");
        assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
        drop(listener);
        let _ = fs::remove_file(&path);

        let not_socket = socket_path("regular-client");
        fs::write(&not_socket, b"not a socket").expect("write regular file");
        let error = UnixClient::connect(&not_socket).expect_err("regular file must be refused");
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
        let _ = fs::remove_file(&not_socket);
    }
}

#[cfg(windows)]
mod windows_transport {
    use super::*;
    use openraid_control::{ServeOutcome, WindowsClient, WindowsServer};

    #[test]
    fn named_pipe_serves_authenticated_same_user_client() {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let name = format!("openraid-control-{}-{id}", std::process::id());
        let server_name = name.clone();
        let handle = thread::spawn(move || {
            let mut server = WindowsServer::new(&server_name).expect("server");
            let mut service = ControlService::new();
            server.serve_one(&mut service).expect("serve")
        });

        let mut last_error = None;
        let mut client = None;
        for _ in 0..400 {
            match WindowsClient::connect(&name) {
                Ok(connected) => {
                    client = Some(connected);
                    break;
                }
                Err(error) => {
                    last_error = Some(error);
                    thread::sleep(Duration::from_millis(5));
                }
            }
        }
        let client = client.unwrap_or_else(|| panic!("connect failed: {last_error:?}"));
        let mut client = ControlClient::new(client);
        let capabilities = client.call(Method::Capabilities).expect("capabilities");
        assert!(capabilities.ok);
        let created = client
            .call(Method::CreateJob {
                array_uuid: "03030303030303030303030303030303".to_string(),
                kind: JobKindName::Scrub,
                total_units: 10,
                throttle: None,
                now_ms: 0,
            })
            .expect("create");
        assert_eq!(job_view(&created).state, JobStateView::Queued);
        drop(client);
        assert_eq!(handle.join().expect("join"), ServeOutcome::Served);
    }

    #[test]
    fn named_pipe_rejects_invalid_names() {
        assert!(WindowsServer::new("").is_err());
        assert!(WindowsServer::new("bad\\name").is_err());
        assert!(WindowsClient::connect("bad/name").is_err());
    }

    #[test]
    fn named_pipe_refuses_a_pre_existing_instance() {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let name = format!("openraid-first-instance-{}-{id}", std::process::id());
        let server_name = name.clone();
        let first = thread::spawn(move || {
            let mut server = WindowsServer::new(&server_name).expect("first server");
            let mut service = ControlService::new();
            server.serve_one(&mut service).expect("serve first client")
        });

        let mut last_error = None;
        let mut client = None;
        for _ in 0..400 {
            match WindowsClient::connect(&name) {
                Ok(connected) => {
                    client = Some(ControlClient::new(connected));
                    break;
                }
                Err(error) => {
                    last_error = Some(error);
                    thread::sleep(Duration::from_millis(5));
                }
            }
        }
        let mut client = client.unwrap_or_else(|| panic!("connect failed: {last_error:?}"));
        // While the first server owns the pipe name, a second server must not
        // create a first instance at the same name.
        let mut second = WindowsServer::new(&name).expect("second server");
        let mut service = ControlService::new();
        assert!(
            second.serve_one(&mut service).is_err(),
            "a pre-existing pipe instance must be refused"
        );

        assert!(client.call(Method::Capabilities).expect("capabilities").ok);
        drop(client);
        assert_eq!(
            first.join().expect("first server thread"),
            ServeOutcome::Served
        );
    }
}
