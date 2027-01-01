use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use openraid_core::{Geometry, RaidLevel, Superblock};
use openraid_inspect::{
    MemberInfo, MemberStatus, inspect_bytes, inspect_path, inspect_paths, render_human, render_json,
};

static NEXT_FILE: AtomicU64 = AtomicU64::new(0);

fn temp_path(label: &str) -> PathBuf {
    let id = NEXT_FILE.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "openraid-inspect-{}-{id}-{label}",
        std::process::id()
    ))
}

fn array_uuid(value: u8) -> [u8; 16] {
    let mut bytes = [0u8; 16];
    bytes[0] = value;
    bytes[15] = value;
    bytes
}

fn fingerprint(value: u8) -> [u8; 32] {
    let mut bytes = [value; 32];
    bytes[0] = value;
    bytes
}

fn image(
    array: [u8; 16],
    member: [u8; 16],
    geometry: Geometry,
    member_blocks: u64,
    file_blocks: u64,
    generation: u64,
    fingerprint_byte: u8,
) -> Vec<u8> {
    let mut bytes = vec![0u8; usize::try_from(file_blocks).expect("blocks") * 4096];
    for copy_id in 0..4u16 {
        let superblock = Superblock::new(
            geometry,
            array,
            member,
            fingerprint(fingerprint_byte),
            member_blocks,
            generation,
            copy_id,
        )
        .expect("superblock");
        let block = superblock.encode().expect("encode");
        let block_index = match copy_id {
            0 => 0,
            1 => 1,
            2 => file_blocks - 2,
            _ => file_blocks - 1,
        };
        let offset = usize::try_from(block_index).expect("index") * 4096;
        bytes[offset..offset + 4096].copy_from_slice(&block);
    }
    bytes
}

fn write_file(path: &Path, bytes: &[u8]) {
    fs::write(path, bytes).expect("write member image");
}

fn geometry() -> Geometry {
    Geometry::new(RaidLevel::Raid5, 4, 2).expect("geometry")
}

fn member_info(report: &openraid_inspect::MemberReport) -> &MemberInfo {
    match &report.status {
        MemberStatus::Member(info) => info,
        other => panic!("expected member, got {other:?}"),
    }
}

#[test]
fn recognized_member_reports_identity_geometry_and_redacted_fingerprint() {
    let bytes = image(array_uuid(1), array_uuid(10), geometry(), 128, 128, 7, 0xAB);
    let status = inspect_bytes(&bytes);
    let MemberStatus::Member(info) = status else {
        panic!("expected member, got {status:?}");
    };
    assert_eq!(info.array_uuid, array_uuid(1));
    assert_eq!(info.member_uuid, array_uuid(10));
    assert_eq!(info.fingerprint_prefix, [0xAB; 4]);
    assert_eq!(info.geometry, geometry());
    assert_eq!(info.member_blocks, 128);
    assert_eq!(info.file_blocks, 128);
    assert_eq!(info.generation, 7);
    assert_eq!(info.valid_copy_mask, 0b1111);
    assert!(!info.capacity_mismatch);
}

#[test]
fn malformed_or_ambiguous_images_are_classified_without_panicking() {
    assert_eq!(
        inspect_bytes(&[0u8; 100]),
        MemberStatus::NotBlockAligned { bytes: 100 }
    );
    assert_eq!(
        inspect_bytes(&vec![0u8; 4096 * 8]),
        MemberStatus::TooSmall { blocks: 8 }
    );
    assert_eq!(
        inspect_bytes(&vec![0u8; 4096 * 128]),
        MemberStatus::Unrecognized
    );

    // Two valid copies at the highest generation disagree on member identity.
    let mut bytes = image(array_uuid(1), array_uuid(10), geometry(), 128, 128, 4, 0x11);
    for copy_id in [2u16, 3] {
        let superblock = Superblock::new(
            geometry(),
            array_uuid(1),
            array_uuid(11),
            fingerprint(0x22),
            128,
            5,
            copy_id,
        )
        .expect("superblock");
        let block = superblock.encode().expect("encode");
        let block_index = if copy_id == 2 { 126 } else { 127 };
        bytes[block_index * 4096..(block_index + 1) * 4096].copy_from_slice(&block);
    }
    assert_eq!(inspect_bytes(&bytes), MemberStatus::Ambiguous);

    // Duplicate copy ids are rejected as an ambiguous copy set.
    let mut bytes = image(array_uuid(1), array_uuid(10), geometry(), 128, 128, 4, 0x11);
    let duplicate = Superblock::new(
        geometry(),
        array_uuid(1),
        array_uuid(10),
        fingerprint(0x11),
        128,
        4,
        0,
    )
    .expect("superblock")
    .encode()
    .expect("encode");
    bytes[4096..8192].copy_from_slice(&duplicate);
    assert_eq!(inspect_bytes(&bytes), MemberStatus::Ambiguous);
}

#[test]
fn file_inspection_reads_only_superblocks_and_detects_capacity_mismatch() {
    let path = temp_path("member");
    let bytes = image(array_uuid(1), array_uuid(10), geometry(), 128, 128, 7, 0x33);
    write_file(&path, &bytes);
    let report = inspect_path(&path);
    let info = member_info(&report);
    assert_eq!(info.generation, 7);
    assert!(!info.capacity_mismatch);
    // Inspection is read-only.
    assert_eq!(fs::read(&path).expect("read back"), bytes);

    // A valid superblock that claims a different member size is flagged.
    let mismatch_path = temp_path("capacity");
    let mismatch = image(array_uuid(1), array_uuid(11), geometry(), 129, 128, 7, 0x33);
    write_file(&mismatch_path, &mismatch);
    let report = inspect_path(&mismatch_path);
    let info = member_info(&report);
    assert_eq!(info.member_blocks, 129);
    assert_eq!(info.file_blocks, 128);
    assert!(info.capacity_mismatch);

    // An unreadable path is reported, not treated as a member.
    let missing = temp_path("missing");
    assert!(matches!(
        inspect_path(&missing).status,
        MemberStatus::ReadError(_)
    ));
    let _ = fs::remove_file(path);
    let _ = fs::remove_file(mismatch_path);
}

#[test]
fn array_summary_reports_missing_stale_duplicate_and_conflicting_members() {
    let dir = temp_path("set");
    fs::create_dir_all(&dir).expect("tmp dir");
    let paths: Vec<PathBuf> = (0..4)
        .map(|index| dir.join(format!("member-{index}.img")))
        .collect();
    let generations = [4u64, 5, 7, 7];
    for (index, path) in paths.iter().enumerate() {
        write_file(
            path,
            &image(
                array_uuid(1),
                array_uuid(10 + index as u8),
                geometry(),
                128,
                128,
                generations[index],
                0x40 + index as u8,
            ),
        );
    }
    let inspection = inspect_paths(&paths);
    assert_eq!(inspection.arrays.len(), 1);
    let array = &inspection.arrays[0];
    assert_eq!(array.array_uuid, array_uuid(1));
    assert_eq!(array.geometry, geometry());
    assert_eq!(array.expected_members, 4);
    assert_eq!(array.observed_members, 4);
    assert_eq!(array.missing_members, 0);
    assert_eq!(array.unexpected_members, 0);
    assert_eq!((array.generation_min, array.generation_max), (4, 7));
    assert_eq!(
        array.stale_member_uuids,
        vec![array_uuid(10), array_uuid(11)]
    );
    assert!(array.duplicate_member_uuids.is_empty());
    assert!(!array.conflicting_geometry);
    assert!(!array.capacity_mismatch);

    // Three members -> one missing.
    let three = inspect_paths(&paths[..3]);
    let array = &three.arrays[0];
    assert_eq!(array.observed_members, 3);
    assert_eq!(array.missing_members, 1);
    assert_eq!(array.unexpected_members, 0);

    // A duplicate member UUID and a different geometry are surfaced.
    let duplicate_path = dir.join("duplicate.img");
    write_file(
        &duplicate_path,
        &image(
            array_uuid(1),
            array_uuid(10),
            Geometry::new(RaidLevel::Raid5, 4, 1).expect("geometry"),
            128,
            128,
            8,
            0x99,
        ),
    );
    let mut with_duplicate = paths.clone();
    with_duplicate.push(duplicate_path);
    let inspection = inspect_paths(&with_duplicate);
    let array = &inspection.arrays[0];
    assert_eq!(array.observed_members, 5);
    assert_eq!(array.missing_members, 0);
    assert_eq!(array.unexpected_members, 1);
    assert_eq!(array.duplicate_member_uuids, vec![array_uuid(10)]);
    assert!(array.conflicting_geometry);

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn reports_redact_full_fingerprints_and_are_deterministic() {
    let path = temp_path("redact");
    let bytes = image(array_uuid(1), array_uuid(10), geometry(), 128, 128, 7, 0xAB);
    write_file(&path, &bytes);
    let inspection = inspect_paths(std::slice::from_ref(&path));
    let json = render_json(&inspection);
    let human = render_human(&inspection);
    let full_fingerprint = "ab".repeat(32);
    assert!(!json.to_lowercase().contains(&full_fingerprint));
    assert!(!human.to_lowercase().contains(&full_fingerprint));
    assert!(json.contains("\"fingerprint_prefix\": \"abababab\""));
    assert!(json.contains("\"read_only\": true"));
    assert_eq!(json, render_json(&inspection));
    assert_eq!(human, render_human(&inspection));
    let _ = fs::remove_file(path);
}

#[test]
fn cli_emits_json_human_output_and_usage_or_read_error_exit_codes() {
    let binary = env!("CARGO_BIN_EXE_openraid-inspect");
    let path = temp_path("cli");
    write_file(
        &path,
        &image(array_uuid(1), array_uuid(10), geometry(), 128, 128, 7, 0x55),
    );
    let before = fs::read(&path).expect("read");
    let output = Command::new(binary)
        .arg("--json")
        .arg(&path)
        .output()
        .expect("run inspector");
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).expect("utf8");
    assert!(stdout.contains("\"tool\": \"openraid-inspect\""));
    assert!(stdout.contains("\"status\": \"member\""));
    assert_eq!(fs::read(&path).expect("read back"), before);

    let human = Command::new(binary)
        .arg(&path)
        .output()
        .expect("run inspector");
    assert!(human.status.success());
    let stdout = String::from_utf8(human.stdout).expect("utf8");
    assert!(stdout.contains("read-only"));
    assert!(stdout.contains("array_uuid:"));

    let usage = Command::new(binary).output().expect("run usage");
    assert_eq!(usage.status.code(), Some(64));

    let missing = Command::new(binary)
        .arg(temp_path("does-not-exist"))
        .output()
        .expect("run missing");
    assert_eq!(missing.status.code(), Some(65));
    let stdout = String::from_utf8(missing.stdout).expect("utf8");
    assert!(stdout.contains("read_error"));
    let _ = fs::remove_file(path);
}
