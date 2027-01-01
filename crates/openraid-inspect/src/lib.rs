//! Read-only inspection of OpenRAID ODF v1 member images and devices.
//!
//! This crate opens inputs read-only, reads only the four superblock copies,
//! and never imports, formats, writes, or mounts anything.

use std::fmt::Write as _;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use openraid_core::{CopySetError, Geometry, SUPERBLOCK_SIZE, select_superblock};

mod support;

pub use support::{Redactor, SupportJob, SupportMember, SupportReport};

pub const BLOCK_SIZE: usize = 4096;
pub const MIN_MEMBER_BLOCKS: u64 = 64;

/// Result of inspecting one input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MemberStatus {
    Member(MemberInfo),
    Unrecognized,
    Ambiguous,
    TooSmall { blocks: u64 },
    NotBlockAligned { bytes: u64 },
    ReadError(String),
}

/// Public metadata for one recognized member. The device fingerprint is
/// represented only by a short prefix so reports do not expose the full
/// hardware-derived value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberInfo {
    pub array_uuid: [u8; 16],
    pub member_uuid: [u8; 16],
    pub fingerprint_prefix: [u8; 4],
    pub geometry: Geometry,
    pub member_blocks: u64,
    pub file_blocks: u64,
    pub generation: u64,
    pub copy_id: u16,
    pub valid_copy_mask: u8,
    pub capacity_mismatch: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberReport {
    pub path: String,
    pub status: MemberStatus,
}

/// Summary of one array UUID observed among the recognized inputs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArraySummary {
    pub array_uuid: [u8; 16],
    pub geometry: Geometry,
    pub expected_members: u16,
    pub observed_members: u32,
    pub missing_members: u16,
    pub unexpected_members: u32,
    pub generation_min: u64,
    pub generation_max: u64,
    pub stale_member_uuids: Vec<[u8; 16]>,
    pub duplicate_member_uuids: Vec<[u8; 16]>,
    pub conflicting_geometry: bool,
    pub capacity_mismatch: bool,
}

/// Complete inspection result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inspection {
    pub members: Vec<MemberReport>,
    pub arrays: Vec<ArraySummary>,
}

fn hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(&mut text, "{byte:02x}");
    }
    text
}

fn inspect_superblocks(
    file_blocks: u64,
    head_a: &[u8],
    head_b: &[u8],
    tail_a: &[u8],
    tail_b: &[u8],
) -> MemberStatus {
    match select_superblock([head_a, head_b, tail_a, tail_b]) {
        Ok(selected) => {
            let value = selected.superblock;
            let mut fingerprint_prefix = [0u8; 4];
            fingerprint_prefix.copy_from_slice(&value.device_fingerprint[..4]);
            MemberStatus::Member(MemberInfo {
                array_uuid: value.array_uuid,
                member_uuid: value.member_uuid,
                fingerprint_prefix,
                geometry: value.geometry,
                member_blocks: value.member_blocks,
                file_blocks,
                generation: value.generation,
                copy_id: value.copy_id,
                valid_copy_mask: selected.valid_copy_mask,
                capacity_mismatch: value.member_blocks != file_blocks,
            })
        }
        Err(CopySetError::NoValidCopies) => MemberStatus::Unrecognized,
        Err(_) => MemberStatus::Ambiguous,
    }
}

/// Inspect the full bytes of a member image.
pub fn inspect_bytes(bytes: &[u8]) -> MemberStatus {
    if !bytes.len().is_multiple_of(BLOCK_SIZE) {
        return MemberStatus::NotBlockAligned {
            bytes: bytes.len() as u64,
        };
    }
    let blocks = (bytes.len() / BLOCK_SIZE) as u64;
    if blocks < MIN_MEMBER_BLOCKS {
        return MemberStatus::TooSmall { blocks };
    }
    let first = (blocks - 2) as usize * BLOCK_SIZE;
    let last = (blocks - 1) as usize * BLOCK_SIZE;
    inspect_superblocks(
        blocks,
        &bytes[..BLOCK_SIZE],
        &bytes[BLOCK_SIZE..BLOCK_SIZE * 2],
        &bytes[first..first + BLOCK_SIZE],
        &bytes[last..last + BLOCK_SIZE],
    )
}

fn read_block(file: &mut File, block: u64) -> Result<[u8; BLOCK_SIZE], String> {
    let offset = block
        .checked_mul(BLOCK_SIZE as u64)
        .ok_or_else(|| "block offset overflow".to_string())?;
    file.seek(SeekFrom::Start(offset))
        .map_err(|error| error.to_string())?;
    let mut buffer = [0u8; BLOCK_SIZE];
    file.read_exact(&mut buffer)
        .map_err(|error| error.to_string())?;
    Ok(buffer)
}

/// Inspect one file or block-device path, reading only its superblock copies.
pub fn inspect_path(path: &Path) -> MemberReport {
    let shown_path = path.to_string_lossy().into_owned();
    let status = match inspect_file_inner(path) {
        Ok(status) => status,
        Err(error) => MemberStatus::ReadError(error),
    };
    MemberReport {
        path: shown_path,
        status,
    }
}

fn inspect_file_inner(path: &Path) -> Result<MemberStatus, String> {
    let metadata = std::fs::metadata(path).map_err(|error| error.to_string())?;
    let bytes = metadata.len();
    if !bytes.is_multiple_of(BLOCK_SIZE as u64) {
        return Ok(MemberStatus::NotBlockAligned { bytes });
    }
    let blocks = bytes / BLOCK_SIZE as u64;
    if blocks < MIN_MEMBER_BLOCKS {
        return Ok(MemberStatus::TooSmall { blocks });
    }
    let mut file = File::open(path).map_err(|error| error.to_string())?;
    let head_a = read_block(&mut file, 0)?;
    let head_b = read_block(&mut file, 1)?;
    let tail_a = read_block(&mut file, blocks - 2)?;
    let tail_b = read_block(&mut file, blocks - 1)?;
    Ok(inspect_superblocks(
        blocks, &head_a, &head_b, &tail_a, &tail_b,
    ))
}

/// Introspect the four superblocks from raw blocks without touching a file.
pub fn inspect_member(
    file_blocks: u64,
    head_a: &[u8],
    head_b: &[u8],
    tail_a: &[u8],
    tail_b: &[u8],
) -> MemberStatus {
    if file_blocks < MIN_MEMBER_BLOCKS {
        return MemberStatus::TooSmall {
            blocks: file_blocks,
        };
    }
    if head_a.len() != SUPERBLOCK_SIZE
        || head_b.len() != SUPERBLOCK_SIZE
        || tail_a.len() != SUPERBLOCK_SIZE
        || tail_b.len() != SUPERBLOCK_SIZE
    {
        return MemberStatus::NotBlockAligned {
            bytes: (head_a.len() + head_b.len() + tail_a.len() + tail_b.len()) as u64,
        };
    }
    inspect_superblocks(file_blocks, head_a, head_b, tail_a, tail_b)
}

/// Inspect every path and summarize arrays by array UUID.
pub fn inspect_paths(paths: &[PathBuf]) -> Inspection {
    let members: Vec<MemberReport> = paths.iter().map(|path| inspect_path(path)).collect();
    let arrays = summarize_arrays(&members);
    Inspection { members, arrays }
}

fn summarize_arrays(members: &[MemberReport]) -> Vec<ArraySummary> {
    let infos: Vec<&MemberInfo> = members
        .iter()
        .filter_map(|report| match &report.status {
            MemberStatus::Member(info) => Some(info),
            _ => None,
        })
        .collect();
    let mut groups: Vec<([u8; 16], Vec<&MemberInfo>)> = Vec::new();
    for info in infos {
        match groups.iter_mut().find(|(uuid, _)| *uuid == info.array_uuid) {
            Some((_, group)) => group.push(info),
            None => groups.push((info.array_uuid, vec![info])),
        }
    }
    groups.sort_by_key(|(uuid, _)| *uuid);
    groups
        .into_iter()
        .map(|(array_uuid, mut group)| {
            group.sort_by_key(|info| info.member_uuid);
            let geometry = group[0].geometry;
            let expected_members = geometry.members();
            let observed_members = u32::try_from(group.len()).unwrap_or(u32::MAX);
            let missing_members = expected_members
                .saturating_sub(u16::try_from(observed_members).unwrap_or(u16::MAX));
            let unexpected_members = observed_members.saturating_sub(u32::from(expected_members));
            let generation_min = group.iter().map(|info| info.generation).min().unwrap_or(0);
            let generation_max = group.iter().map(|info| info.generation).max().unwrap_or(0);
            let stale_member_uuids = group
                .iter()
                .filter(|info| info.generation < generation_max)
                .map(|info| info.member_uuid)
                .collect();
            let mut duplicate_member_uuids = Vec::new();
            for (index, info) in group.iter().enumerate() {
                if group[..index]
                    .iter()
                    .any(|earlier| earlier.member_uuid == info.member_uuid)
                    && !duplicate_member_uuids.contains(&info.member_uuid)
                {
                    duplicate_member_uuids.push(info.member_uuid);
                }
            }
            let conflicting_geometry = group.iter().any(|info| info.geometry != geometry);
            let capacity_mismatch = group.iter().any(|info| info.capacity_mismatch);
            ArraySummary {
                array_uuid,
                geometry,
                expected_members,
                observed_members,
                missing_members,
                unexpected_members,
                generation_min,
                generation_max,
                stale_member_uuids,
                duplicate_member_uuids,
                conflicting_geometry,
                capacity_mismatch,
            }
        })
        .collect()
}

fn json_escape(text: &str) -> String {
    let mut output = String::with_capacity(text.len() + 2);
    output.push('"');
    for character in text.chars() {
        match character {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            value if (value as u32) < 0x20 => {
                let _ = write!(&mut output, "\\u{:04x}", value as u32);
            }
            value => output.push(value),
        }
    }
    output.push('"');
    output
}

fn status_name(status: &MemberStatus) -> &'static str {
    match status {
        MemberStatus::Member(_) => "member",
        MemberStatus::Unrecognized => "unrecognized",
        MemberStatus::Ambiguous => "ambiguous",
        MemberStatus::TooSmall { .. } => "too_small",
        MemberStatus::NotBlockAligned { .. } => "not_block_aligned",
        MemberStatus::ReadError(_) => "read_error",
    }
}

pub fn render_json(inspection: &Inspection) -> String {
    let mut out = String::new();
    out.push_str("{\n  \"tool\": \"openraid-inspect\",\n  \"read_only\": true,\n");
    let _ = writeln!(&mut out, "  \"block_size\": {BLOCK_SIZE},");
    out.push_str("  \"members\": [");
    for (index, report) in inspection.members.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str("\n    {");
        let _ = write!(&mut out, "\"path\": {}, ", json_escape(&report.path));
        let _ = write!(&mut out, "\"status\": \"{}\"", status_name(&report.status));
        match &report.status {
            MemberStatus::Member(info) => {
                let _ = write!(
                    &mut out,
                    ", \"array_uuid\": \"{}\", \"member_uuid\": \"{}\", \"fingerprint_prefix\": \"{}\", \"level\": \"{}\", \"members\": {}, \"stripe_blocks\": {}, \"member_blocks\": {}, \"file_blocks\": {}, \"generation\": {}, \"copy_id\": {}, \"valid_copy_mask\": {}, \"capacity_mismatch\": {}",
                    hex(&info.array_uuid),
                    hex(&info.member_uuid),
                    hex(&info.fingerprint_prefix),
                    info.geometry.level().name(),
                    info.geometry.members(),
                    info.geometry.stripe_blocks(),
                    info.member_blocks,
                    info.file_blocks,
                    info.generation,
                    info.copy_id,
                    info.valid_copy_mask,
                    info.capacity_mismatch
                );
            }
            MemberStatus::TooSmall { blocks } => {
                let _ = write!(&mut out, ", \"blocks\": {blocks}");
            }
            MemberStatus::NotBlockAligned { bytes } => {
                let _ = write!(&mut out, ", \"bytes\": {bytes}");
            }
            MemberStatus::ReadError(message) => {
                let _ = write!(&mut out, ", \"error\": {}", json_escape(message));
            }
            MemberStatus::Unrecognized | MemberStatus::Ambiguous => {}
        }
        out.push('}');
    }
    if !inspection.members.is_empty() {
        out.push_str("\n  ");
    }
    out.push_str("],\n  \"arrays\": [");
    for (index, array) in inspection.arrays.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str("\n    {");
        let stale: Vec<String> = array
            .stale_member_uuids
            .iter()
            .map(|uuid| format!("\"{}\"", hex(uuid)))
            .collect();
        let duplicates: Vec<String> = array
            .duplicate_member_uuids
            .iter()
            .map(|uuid| format!("\"{}\"", hex(uuid)))
            .collect();
        let _ = write!(
            &mut out,
            "\"array_uuid\": \"{}\", \"level\": \"{}\", \"members\": {}, \"stripe_blocks\": {}, \"expected_members\": {}, \"observed_members\": {}, \"missing_members\": {}, \"unexpected_members\": {}, \"generation_min\": {}, \"generation_max\": {}, \"stale_member_uuids\": [{}], \"duplicate_member_uuids\": [{}], \"conflicting_geometry\": {}, \"capacity_mismatch\": {}",
            hex(&array.array_uuid),
            array.geometry.level().name(),
            array.geometry.members(),
            array.geometry.stripe_blocks(),
            array.expected_members,
            array.observed_members,
            array.missing_members,
            array.unexpected_members,
            array.generation_min,
            array.generation_max,
            stale.join(", "),
            duplicates.join(", "),
            array.conflicting_geometry,
            array.capacity_mismatch
        );
        out.push('}');
    }
    if !inspection.arrays.is_empty() {
        out.push_str("\n  ");
    }
    out.push_str("]\n}\n");
    out
}

pub fn render_human(inspection: &Inspection) -> String {
    let mut out = String::new();
    out.push_str("OpenRAID inspection (read-only; no import, no writes)\n");
    out.push_str("\nMembers:\n");
    for report in &inspection.members {
        let _ = writeln!(&mut out, "  {}", report.path);
        match &report.status {
            MemberStatus::Member(info) => {
                let _ = writeln!(&mut out, "    status: member");
                let _ = writeln!(&mut out, "    array_uuid: {}", hex(&info.array_uuid));
                let _ = writeln!(&mut out, "    member_uuid: {}", hex(&info.member_uuid));
                let _ = writeln!(
                    &mut out,
                    "    fingerprint_prefix: {}",
                    hex(&info.fingerprint_prefix)
                );
                let _ = writeln!(
                    &mut out,
                    "    geometry: {} members={} stripe_blocks={}",
                    info.geometry.level().name(),
                    info.geometry.members(),
                    info.geometry.stripe_blocks()
                );
                let _ = writeln!(
                    &mut out,
                    "    member_blocks: {} (file_blocks: {})",
                    info.member_blocks, info.file_blocks
                );
                let _ = writeln!(
                    &mut out,
                    "    generation: {} copy_id: {} valid_copy_mask: {}",
                    info.generation, info.copy_id, info.valid_copy_mask
                );
                if info.capacity_mismatch {
                    let _ = writeln!(
                        &mut out,
                        "    WARNING: file size does not match member_blocks from metadata"
                    );
                }
            }
            MemberStatus::Unrecognized => {
                let _ = writeln!(
                    &mut out,
                    "    status: unrecognized (not an ODF member or no readable superblock copy)"
                );
            }
            MemberStatus::Ambiguous => {
                let _ = writeln!(
                    &mut out,
                    "    status: ambiguous (conflicting or misplaced superblock copies)"
                );
            }
            MemberStatus::TooSmall { blocks } => {
                let _ = writeln!(&mut out, "    status: too_small ({blocks} blocks)");
            }
            MemberStatus::NotBlockAligned { bytes } => {
                let _ = writeln!(
                    &mut out,
                    "    status: not_block_aligned ({bytes} bytes; expected a multiple of {BLOCK_SIZE})"
                );
            }
            MemberStatus::ReadError(message) => {
                let _ = writeln!(&mut out, "    status: read_error ({message})");
            }
        }
    }
    out.push_str("\nArrays:\n");
    if inspection.arrays.is_empty() {
        out.push_str("  (no recognized members)\n");
    }
    for array in &inspection.arrays {
        let _ = writeln!(&mut out, "  array_uuid: {}", hex(&array.array_uuid));
        let _ = writeln!(
            &mut out,
            "    geometry: {} members={} stripe_blocks={}",
            array.geometry.level().name(),
            array.geometry.members(),
            array.geometry.stripe_blocks()
        );
        let _ = writeln!(
            &mut out,
            "    observed/expected members: {}/{} (missing {}, unexpected {})",
            array.observed_members,
            array.expected_members,
            array.missing_members,
            array.unexpected_members
        );
        let _ = writeln!(
            &mut out,
            "    generations: {}..{}",
            array.generation_min, array.generation_max
        );
        if !array.stale_member_uuids.is_empty() {
            let stale: Vec<String> = array
                .stale_member_uuids
                .iter()
                .map(|uuid| hex(uuid))
                .collect();
            let _ = writeln!(&mut out, "    stale members: {}", stale.join(", "));
        }
        if !array.duplicate_member_uuids.is_empty() {
            let duplicate: Vec<String> = array
                .duplicate_member_uuids
                .iter()
                .map(|uuid| hex(uuid))
                .collect();
            let _ = writeln!(
                &mut out,
                "    duplicate member UUIDs: {}",
                duplicate.join(", ")
            );
        }
        if array.conflicting_geometry {
            let _ = writeln!(&mut out, "    WARNING: members report different geometry");
        }
        if array.capacity_mismatch {
            let _ = writeln!(
                &mut out,
                "    WARNING: one or more files differ from metadata member_blocks"
            );
        }
    }
    out
}
