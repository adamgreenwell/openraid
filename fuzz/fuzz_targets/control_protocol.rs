#![no_main]

use libfuzzer_sys::fuzz_target;
use openraid_control::ControlService;

// Raw UTF-8 input into the control protocol decoder and in-process service.
// Every response must remain valid JSON with an id and ok field, regardless of
// how malformed the request is.
fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let mut service = ControlService::new();
    let response = service.handle_json(text);
    let value: serde_json::Value =
        serde_json::from_str(&response).expect("control response must be valid JSON");
    assert!(value.get("id").is_some());
    assert!(value.get("ok").is_some());
    assert!(value.get("api").is_some());
});
