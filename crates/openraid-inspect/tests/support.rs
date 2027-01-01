use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use openraid_core::{Geometry, RaidLevel, Superblock};
use openraid_inspect::{
    Inspection, Redactor, SupportJob, SupportReport, inspect_paths, render_json,
};

static NEXT_FILE: AtomicU64 = AtomicU64::new(0);

fn temp_path(label: &str) -> PathBuf {
    let id = NEXT_FILE.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "openraid-support-{}-{id}-{label}",
        std::process::id()
    ))
}

fn image_bytes() -> Vec<u8> {
    let geometry = Geometry::new(RaidLevel::Raid5, 4, 2).expect("geometry");
    let mut bytes = vec![0u8; 128 * 4096];
    let fingerprint = [0xABu8; 32];
    for copy_id in 0..4u16 {
        let superblock =
            Superblock::new(geometry, [1u8; 16], [2u8; 16], fingerprint, 128, 7, copy_id)
                .expect("superblock");
        let block = superblock.encode().expect("encode");
        let block_index = match copy_id {
            0 => 0,
            1 => 1,
            2 => 126,
            _ => 127,
        };
        bytes[block_index * 4096..(block_index + 1) * 4096].copy_from_slice(&block);
    }
    bytes
}

#[test]
fn redactor_removes_serial_credentials_paths_and_private_keys() {
    let redactor = Redactor::with_serials(["SN-12345"]);
    let unix_path = format!("{}{}/private/report.txt", "/Users/", "alice");
    let windows_path = format!("C:{}Users{}bob{}data{}file.img", '\\', '\\', '\\', '\\');
    let begin = format!("-----BEGIN {}-----", "PRIVATE KEY");
    let end = format!("-----END {}-----", "PRIVATE KEY");
    let input = format!(
        "serial SN-12345 at {unix_path}\n\
         windows {windows_path}\n\
         password=hunter2 other-things-here\n\
         Authorization: Bearer abcdef123456\n\
         token = xyz987\n\
         Bearer zzzzzz\n\
         keep this text\n\
         {begin}\n\
         c2VjcmV0\n\
         {end}\n"
    );
    let output = redactor.redact(&input);
    for secret in [
        "SN-12345",
        "hunter2",
        "abcdef123456",
        "xyz987",
        "zzzzzz",
        "c2VjcmV0",
    ] {
        assert!(!output.contains(secret), "leaked {secret}: {output}");
    }
    assert!(!output.contains(&unix_path));
    assert!(!output.contains(&windows_path));
    assert!(output.contains("<redacted-serial>"));
    assert!(output.contains("<redacted-path>"));
    assert!(output.contains("<redacted-credential>"));
    assert!(output.contains("<redacted-private-key>"));
    assert!(output.contains("keep this text"));
}

#[test]
fn redactor_leaves_ordinary_text_alone() {
    let redactor = Redactor::new();
    let text = "array raid5 looks degraded; generation 5 follows generation 4";
    assert_eq!(redactor.redact(text), text);
}

#[test]
fn support_report_omits_paths_and_redacts_jobs_and_notes() {
    let path = temp_path("member");
    fs::write(&path, image_bytes()).expect("write image");
    let inspection: Inspection = inspect_paths(std::slice::from_ref(&path));
    let jobs = [SupportJob {
        id: 3,
        kind: "scrub".to_string(),
        state: "completed".to_string(),
        completed_units: 10,
        total_units: 10,
    }];
    let note_path = format!("{}{}/private/report.txt", "/Users/", "alice");
    let notes = [format!(
        "serial SN-999 at {note_path}; password=topsecret; note ok"
    )];
    let redactor = Redactor::with_serials(["SN-999"]);
    let report = SupportReport::from_inspection(&inspection, &jobs, &notes, &redactor);
    assert_eq!(report.format_version, 1);
    assert!(report.read_only);
    assert_eq!(report.members.len(), 1);
    assert_eq!(report.members[0].label, "member-1");
    assert_eq!(report.members[0].status, "member");
    assert_eq!(report.jobs, jobs);
    assert!(!report.notes[0].contains("SN-999"));

    let json = report.render_json();
    let text = report.render_text();
    let original_path = path.to_string_lossy();
    for output in [&json, &text] {
        assert!(!output.contains(original_path.as_ref()));
        assert!(!output.contains("SN-999"));
        assert!(!output.contains(&note_path));
        assert!(!output.contains("topsecret"));
        assert!(!output.contains(&"ab".repeat(32)));
        assert!(output.contains("member-1"));
        assert!(output.contains("fingerprint_prefix"));
    }
    assert!(json.contains("\"format_version\": 1"));
    assert!(json.contains("\"read_only\": true"));
    assert!(json.contains("\"label\": \"member-1\""));
    assert!(!json.contains("\"path\""));
    assert!(json.contains("<redacted-serial>"));
    assert!(json.contains("<redacted-path>"));
    assert!(json.contains("<redacted-credential>"));
    assert!(!json.contains("\"tools\""));
    assert!(json.contains("\"tool\": \"openraid-support\""));
    assert!(json.contains("\"id\": 3"));
    assert!(text.contains("OpenRAID support report"));
    assert!(text.contains("scrub"));

    let default_report = SupportReport::from(&inspection);
    assert_eq!(default_report.members.len(), 1);
    assert!(default_report.notes.is_empty());
    // The ordinary inspector output is still deterministic and path-bearing;
    // only the support report substitutes member aliases and redacts notes.
    assert!(render_json(&inspection).contains("\"path\""));
    let _ = fs::remove_file(path);
}
