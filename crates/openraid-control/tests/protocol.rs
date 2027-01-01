use openraid_control::{
    API_MAJOR, API_MINOR, ApiVersion, ControlService, ErrorCode, EventKindView, JobKindName,
    JobStateView, JobView, Method, PROTOCOL, Request, Response, ResultBody, ThrottleSpec,
};

const ARRAY_A: &str = "01010101010101010101010101010101";
const ARRAY_B: &str = "02020202020202020202020202020202";

fn call(service: &mut ControlService, id: u64, method: serde_json::Value) -> Response {
    let request = serde_json::json!({
        "id": id,
        "api": {"major": API_MAJOR, "minor": API_MINOR},
        "method": method,
    });
    let text = service.handle_json(&request.to_string());
    serde_json::from_str::<Response>(&text).expect("response JSON")
}

fn job(response: &Response) -> &JobView {
    assert!(response.ok, "unexpected error: {:?}", response.error);
    match response.result.as_ref().expect("result") {
        ResultBody::Job { job } => job,
        other => panic!("expected Job result, got {other:?}"),
    }
}

fn error_code(response: &Response) -> ErrorCode {
    assert!(!response.ok);
    assert!(response.result.is_none());
    response.error.as_ref().expect("error").code
}

#[test]
fn typed_requests_and_responses_roundtrip_through_json() {
    let request = Request {
        id: 42,
        api: ApiVersion::CURRENT,
        method: Method::CreateJob {
            array_uuid: ARRAY_A.to_string(),
            kind: JobKindName::Rebuild,
            total_units: 100,
            throttle: Some(ThrottleSpec {
                units_per_second: 10,
                burst_units: 20,
            }),
            now_ms: 5,
        },
    };
    let text = serde_json::to_string(&request).expect("encode request");
    assert!(text.contains("\"api\":{\"major\":1,\"minor\":0}"));
    assert!(text.contains("\"type\":\"create_job\""));
    assert!(text.contains("\"kind\":\"rebuild\""));
    assert_eq!(
        serde_json::from_str::<Request>(&text).expect("decode"),
        request
    );

    let response = Response {
        id: 42,
        api: ApiVersion::CURRENT,
        ok: true,
        result: Some(ResultBody::Job {
            job: JobView {
                id: 1,
                array_uuid: ARRAY_A.to_string(),
                kind: JobKindName::Rebuild,
                state: JobStateView::Running,
                completed_units: 3,
                total_units: 100,
                throttle: None,
                available_tokens: 0,
                created_at_ms: 1,
                last_update_ms: 2,
            },
        }),
        error: None,
    };
    let text = serde_json::to_string(&response).expect("encode response");
    assert!(text.contains("\"state\":\"running\""));
    assert_eq!(
        serde_json::from_str::<Response>(&text).expect("decode"),
        response
    );
}

#[test]
fn capabilities_discover_the_job_protocol() {
    let mut service = ControlService::new();
    let response = call(&mut service, 1, serde_json::json!({"type": "capabilities"}));
    assert_eq!(response.id, 1);
    assert_eq!(response.api, ApiVersion::CURRENT);
    match response.result.expect("result") {
        ResultBody::Capabilities { capabilities } => {
            assert_eq!(capabilities.protocol, PROTOCOL);
            assert_eq!((capabilities.api_major, capabilities.api_minor), (1, 0));
            assert_eq!(capabilities.job_kinds.len(), 5);
            assert!(capabilities.job_kinds.contains(&JobKindName::QuickZero));
            assert!(capabilities.event_stream);
            assert!(!capabilities.plan_apply);
            assert!(!capabilities.inspection);
            for method in [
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
            ] {
                assert!(capabilities.methods.iter().any(|name| name == method));
            }
        }
        other => panic!("unexpected result {other:?}"),
    }
}

#[test]
fn job_lifecycle_runs_through_the_json_protocol() {
    let mut service = ControlService::new();
    let created = call(
        &mut service,
        1,
        serde_json::json!({
            "type": "create_job",
            "array_uuid": ARRAY_A,
            "kind": "rebuild",
            "total_units": 100,
            "throttle": null,
            "now_ms": 10
        }),
    );
    assert_eq!(created.id, 1);
    let view = job(&created).clone();
    assert_eq!(view.id, 1);
    assert_eq!(view.array_uuid, ARRAY_A);
    assert_eq!(view.kind, JobKindName::Rebuild);
    assert_eq!(view.state, JobStateView::Queued);
    assert_eq!((view.completed_units, view.total_units), (0, 100));
    assert_eq!(view.created_at_ms, 10);

    let started = call(
        &mut service,
        2,
        serde_json::json!({"type": "start_job", "job": 1, "now_ms": 20}),
    );
    assert_eq!(job(&started).state, JobStateView::Running);
    let progressed = call(
        &mut service,
        3,
        serde_json::json!({
            "type": "report_progress",
            "job": 1,
            "completed_units": 25,
            "now_ms": 30
        }),
    );
    assert_eq!(job(&progressed).completed_units, 25);
    let paused = call(
        &mut service,
        4,
        serde_json::json!({"type": "pause_job", "job": 1, "now_ms": 40}),
    );
    assert_eq!(job(&paused).state, JobStateView::Paused);
    let resumed = call(
        &mut service,
        5,
        serde_json::json!({"type": "resume_job", "job": 1, "now_ms": 50}),
    );
    assert_eq!(job(&resumed).state, JobStateView::Running);
    let budget = call(
        &mut service,
        6,
        serde_json::json!({"type": "available_budget", "job": 1, "now_ms": 60}),
    );
    match budget.result.expect("budget") {
        ResultBody::Budget { allowed_units } => assert_eq!(allowed_units, 75),
        other => panic!("unexpected {other:?}"),
    }
    let completed = call(
        &mut service,
        7,
        serde_json::json!({
            "type": "report_progress",
            "job": 1,
            "completed_units": 100,
            "now_ms": 70
        }),
    );
    assert_eq!(job(&completed).state, JobStateView::Completed);

    let list = call(&mut service, 8, serde_json::json!({"type": "list_jobs"}));
    match list.result.expect("jobs") {
        ResultBody::Jobs { jobs } => {
            assert_eq!(jobs.len(), 1);
            assert_eq!(jobs[0].state, JobStateView::Completed);
        }
        other => panic!("unexpected {other:?}"),
    }
    let events = call(
        &mut service,
        9,
        serde_json::json!({"type": "list_events", "after_sequence": 3}),
    );
    match events.result.expect("events") {
        ResultBody::Events { events } => {
            assert!(!events.is_empty());
            assert!(events.iter().all(|event| event.sequence > 3));
            assert!(events.iter().any(|event| matches!(
                event.event,
                EventKindView::Progress {
                    completed_units: 100,
                    total_units: 100
                }
            )));
            assert!(
                events
                    .iter()
                    .any(|event| matches!(event.event, EventKindView::Completed))
            );
        }
        other => panic!("unexpected {other:?}"),
    }

    let failed = call(
        &mut service,
        10,
        serde_json::json!({
            "type": "fail_job",
            "job": 1,
            "reason": "already terminal",
            "now_ms": 80
        }),
    );
    assert_eq!(error_code(&failed), ErrorCode::InvalidState);
}

#[test]
fn version_negotiation_and_malformed_requests_are_rejected() {
    let mut service = ControlService::new();
    for (major, minor) in [(2u16, 0u16), (1, 1)] {
        let request = serde_json::json!({
            "id": 9,
            "api": {"major": major, "minor": minor},
            "method": {"type": "capabilities"}
        });
        let response: Response =
            serde_json::from_str(&service.handle_json(&request.to_string())).expect("response");
        assert_eq!(response.id, 9);
        assert_eq!(error_code(&response), ErrorCode::UnsupportedVersion);
    }
    let malformed: Response =
        serde_json::from_str(&service.handle_json("{not json")).expect("response");
    assert_eq!(malformed.id, 0);
    assert_eq!(error_code(&malformed), ErrorCode::InvalidRequest);

    let unknown_method = serde_json::json!({
        "id": 10,
        "api": {"major": 1, "minor": 0},
        "method": {"type": "make_coffee"}
    });
    let response: Response =
        serde_json::from_str(&service.handle_json(&unknown_method.to_string())).expect("response");
    assert_eq!(error_code(&response), ErrorCode::InvalidRequest);

    let extra_field = serde_json::json!({
        "id": 11,
        "api": {"major": 1, "minor": 0},
        "method": {"type": "capabilities"},
        "unexpected": true
    });
    let response: Response =
        serde_json::from_str(&service.handle_json(&extra_field.to_string())).expect("response");
    assert_eq!(error_code(&response), ErrorCode::InvalidRequest);
}

#[test]
fn job_errors_map_to_stable_control_error_codes() {
    let mut service = ControlService::new();
    let missing = call(
        &mut service,
        1,
        serde_json::json!({"type": "get_job", "job": 99}),
    );
    assert_eq!(error_code(&missing), ErrorCode::NotFound);

    let bad_uuid = call(
        &mut service,
        2,
        serde_json::json!({
            "type": "create_job",
            "array_uuid": "xyz",
            "kind": "scrub",
            "total_units": 4,
            "throttle": null,
            "now_ms": 0
        }),
    );
    assert_eq!(error_code(&bad_uuid), ErrorCode::InvalidArgument);
    let zero_uuid = call(
        &mut service,
        3,
        serde_json::json!({
            "type": "create_job",
            "array_uuid": "00000000000000000000000000000000",
            "kind": "scrub",
            "total_units": 4,
            "throttle": null,
            "now_ms": 0
        }),
    );
    assert_eq!(error_code(&zero_uuid), ErrorCode::InvalidArgument);
    let zero_total = call(
        &mut service,
        4,
        serde_json::json!({
            "type": "create_job",
            "array_uuid": ARRAY_A,
            "kind": "scrub",
            "total_units": 0,
            "throttle": null,
            "now_ms": 0
        }),
    );
    assert_eq!(error_code(&zero_total), ErrorCode::InvalidArgument);

    let throttled = call(
        &mut service,
        5,
        serde_json::json!({
            "type": "create_job",
            "array_uuid": ARRAY_A,
            "kind": "scrub",
            "total_units": 10,
            "throttle": {"units_per_second": 1, "burst_units": 1},
            "now_ms": 0
        }),
    );
    assert_eq!(job(&throttled).id, 1);

    let conflict = call(
        &mut service,
        6,
        serde_json::json!({
            "type": "create_job",
            "array_uuid": ARRAY_A,
            "kind": "rebuild",
            "total_units": 5,
            "throttle": null,
            "now_ms": 0
        }),
    );
    assert_eq!(error_code(&conflict), ErrorCode::Conflict);
    call(
        &mut service,
        7,
        serde_json::json!({"type": "start_job", "job": 1, "now_ms": 0}),
    );
    let double_start = call(
        &mut service,
        8,
        serde_json::json!({"type": "start_job", "job": 1, "now_ms": 1}),
    );
    assert_eq!(error_code(&double_start), ErrorCode::InvalidState);
    let exceeded = call(
        &mut service,
        9,
        serde_json::json!({
            "type": "report_progress",
            "job": 1,
            "completed_units": 2,
            "now_ms": 0
        }),
    );
    assert_eq!(error_code(&exceeded), ErrorCode::ThrottleExceeded);
    let bad_throttle = call(
        &mut service,
        10,
        serde_json::json!({
            "type": "create_job",
            "array_uuid": ARRAY_B,
            "kind": "scrub",
            "total_units": 10,
            "throttle": {"units_per_second": 0, "burst_units": 1},
            "now_ms": 0
        }),
    );
    assert_eq!(error_code(&bad_throttle), ErrorCode::InvalidArgument);
}
