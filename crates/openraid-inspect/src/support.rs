//! Local support-report generation with redaction of credentials, serials,
//! and paths.

use std::fmt::Write as _;

use super::{ArraySummary, Inspection, MemberInfo, MemberStatus, hex, json_escape, status_name};

/// Text redactor for support notes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Redactor {
    serials: Vec<String>,
}

impl Redactor {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_serials<I, S>(serials: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut redactor = Self::new();
        for serial in serials {
            redactor.add_serial(serial);
        }
        redactor
    }

    pub fn add_serial(&mut self, serial: impl Into<String>) {
        let serial = serial.into();
        if !serial.is_empty() {
            self.serials.push(serial);
        }
    }

    /// Redact known serials, path-like tokens, credentials, and private-key
    /// blocks from free-form text.
    pub fn redact(&self, input: &str) -> String {
        let mut text = input.to_string();
        for serial in &self.serials {
            text = text.replace(serial, "<redacted-serial>");
        }
        let text = redact_paths(&text);
        redact_credentials(&text)
    }
}

fn windows_absolute(token: &str) -> bool {
    let bytes = token.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
}

fn is_path_token(token: &str) -> bool {
    let trimmed = token.trim_matches(|character: char| {
        matches!(
            character,
            '"' | '\'' | '(' | ')' | '[' | ']' | ',' | ';' | '.'
        )
    });
    trimmed.starts_with("file://")
        || (trimmed.starts_with('/') && trimmed.len() > 1)
        || trimmed.starts_with("~/")
        || windows_absolute(trimmed)
}

fn flush_path_token(token: &mut String, output: &mut String) {
    if token.is_empty() {
        return;
    }
    if is_path_token(token) {
        output.push_str("<redacted-path>");
    } else if let Some(separator) = token.find("=/") {
        output.push_str(&token[..=separator]);
        output.push_str("<redacted-path>");
    } else if token.contains("=\"") {
        // Keep the key and replace a quoted value that looks like a path.
        if let Some(equals) = token.find("=\"") {
            let rest = &token[equals + 2..];
            let rest_trimmed = rest.trim_end_matches('"');
            if is_path_token(rest_trimmed) || windows_absolute(rest_trimmed) {
                output.push_str(&token[..=equals]);
                output.push_str("\"<redacted-path>\"");
            } else {
                output.push_str(token);
            }
        } else {
            output.push_str(token);
        }
    } else {
        output.push_str(token);
    }
    token.clear();
}

fn redact_paths(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut token = String::new();
    for character in input.chars() {
        if character.is_whitespace() {
            flush_path_token(&mut token, &mut output);
            output.push(character);
        } else {
            token.push(character);
        }
    }
    flush_path_token(&mut token, &mut output);
    output
}

const CREDENTIAL_KEYWORDS: [&str; 8] = [
    "password",
    "passwd",
    "secret",
    "token",
    "api_key",
    "apikey",
    "authorization",
    "credential",
];

fn find_credential_keyword(lower: &str) -> Option<usize> {
    CREDENTIAL_KEYWORDS
        .iter()
        .filter_map(|keyword| lower.find(keyword))
        .min()
}

fn redact_credentials(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut in_private_key = false;
    for chunk in input.split_inclusive('\n') {
        let (content, newline) = match chunk.strip_suffix('\n') {
            Some(content) => (content, "\n"),
            None => (chunk, ""),
        };
        let lower = content.to_ascii_lowercase();
        let private_marker = lower.contains("private key")
            && (lower.contains("-----begin") || lower.contains("-----end"));
        if in_private_key || private_marker {
            output.push_str("<redacted-private-key>");
            output.push_str(newline);
            if lower.contains("-----begin") && !lower.contains("-----end") {
                in_private_key = true;
            }
            if lower.contains("-----end") {
                in_private_key = false;
            }
            continue;
        }

        if let Some(keyword) = find_credential_keyword(&lower)
            && let Some(separator_offset) = content[keyword..].find([':', '='])
        {
            let separator = keyword + separator_offset;
            output.push_str(&content[..=separator]);
            output.push_str(" <redacted-credential>");
            output.push_str(newline);
            continue;
        }
        if let Some(position) = lower.find("bearer ") {
            let token_start = position + "bearer ".len();
            let remainder = &content[token_start..];
            let trimmed = remainder.trim_start();
            let leading = remainder.len() - trimmed.len();
            output.push_str(&content[..token_start + leading]);
            output.push_str("<redacted-credential>");
            output.push_str(newline);
            continue;
        }
        output.push_str(content);
        output.push_str(newline);
    }
    output
}

/// Job summary supplied by the caller when building a support report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SupportJob {
    pub id: u64,
    pub kind: String,
    pub state: String,
    pub completed_units: u64,
    pub total_units: u64,
}

/// Member entry in a support report. Original paths are never included; the
/// label is a session-local alias.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SupportMember {
    pub label: String,
    pub status: String,
    pub info: Option<MemberInfo>,
}

/// Redacted local support report assembled from an inspection, job summaries,
/// and free-form notes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SupportReport {
    pub format_version: u32,
    pub tool_version: String,
    pub read_only: bool,
    pub members: Vec<SupportMember>,
    pub arrays: Vec<ArraySummary>,
    pub jobs: Vec<SupportJob>,
    pub notes: Vec<String>,
}

impl SupportReport {
    pub fn from_inspection(
        inspection: &Inspection,
        jobs: &[SupportJob],
        notes: &[String],
        redactor: &Redactor,
    ) -> Self {
        let members = inspection
            .members
            .iter()
            .enumerate()
            .map(|(index, report)| SupportMember {
                label: format!("member-{}", index + 1),
                status: status_name(&report.status).to_string(),
                info: match &report.status {
                    MemberStatus::Member(info) => Some(info.clone()),
                    _ => None,
                },
            })
            .collect();
        Self {
            format_version: 1,
            tool_version: env!("CARGO_PKG_VERSION").to_string(),
            read_only: true,
            members,
            arrays: inspection.arrays.clone(),
            jobs: jobs.to_vec(),
            notes: notes.iter().map(|note| redactor.redact(note)).collect(),
        }
    }

    pub fn render_json(&self) -> String {
        let mut out = String::new();
        out.push_str("{\n");
        let _ = writeln!(
            &mut out,
            "  \"format_version\": {}, \"tool\": \"openraid-support\", \"tool_version\": {}, \"read_only\": {},",
            self.format_version,
            json_escape(&self.tool_version),
            self.read_only
        );
        out.push_str("  \"members\": [");
        for (index, member) in self.members.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            out.push_str("\n    {");
            let _ = write!(
                &mut out,
                "\"label\": {}, \"status\": {}",
                json_escape(&member.label),
                json_escape(&member.status)
            );
            if let Some(info) = &member.info {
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
            out.push('}');
        }
        if !self.members.is_empty() {
            out.push_str("\n  ");
        }
        out.push_str("],\n  \"arrays\": [");
        for (index, array) in self.arrays.iter().enumerate() {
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
        if !self.arrays.is_empty() {
            out.push_str("\n  ");
        }
        out.push_str("],\n  \"jobs\": [");
        for (index, job) in self.jobs.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            let _ = write!(
                &mut out,
                "\n    {{\"id\": {}, \"kind\": {}, \"state\": {}, \"completed_units\": {}, \"total_units\": {}}}",
                job.id,
                json_escape(&job.kind),
                json_escape(&job.state),
                job.completed_units,
                job.total_units
            );
        }
        if !self.jobs.is_empty() {
            out.push_str("\n  ");
        }
        out.push_str("],\n  \"notes\": [");
        for (index, note) in self.notes.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            let _ = write!(&mut out, "\n    {}", json_escape(note));
        }
        if !self.notes.is_empty() {
            out.push_str("\n  ");
        }
        out.push_str("]\n}\n");
        out
    }

    pub fn render_text(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(
            &mut out,
            "OpenRAID support report (format {}, tool {}, read-only: {})",
            self.format_version, self.tool_version, self.read_only
        );
        out.push_str("\nMembers:\n");
        for member in &self.members {
            let _ = write!(&mut out, "  {}: {}", member.label, member.status);
            if let Some(info) = &member.info {
                let _ = write!(
                    &mut out,
                    " array_uuid={} member_uuid={} fingerprint_prefix={} level={} members={} stripe_blocks={} member_blocks={} file_blocks={} generation={} copy_id={} valid_copy_mask={} capacity_mismatch={}",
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
            out.push('\n');
        }
        out.push_str("\nArrays:\n");
        if self.arrays.is_empty() {
            out.push_str("  (none)\n");
        }
        for array in &self.arrays {
            let _ = writeln!(
                &mut out,
                "  {} level={} members={} stripe_blocks={} observed/expected={}/{} missing={} unexpected={} generations={}..{} conflicting_geometry={} capacity_mismatch={}",
                hex(&array.array_uuid),
                array.geometry.level().name(),
                array.geometry.members(),
                array.geometry.stripe_blocks(),
                array.observed_members,
                array.expected_members,
                array.missing_members,
                array.unexpected_members,
                array.generation_min,
                array.generation_max,
                array.conflicting_geometry,
                array.capacity_mismatch
            );
        }
        out.push_str("\nJobs:\n");
        if self.jobs.is_empty() {
            out.push_str("  (none)\n");
        }
        for job in &self.jobs {
            let _ = writeln!(
                &mut out,
                "  #{} {} state={} progress={}/{}",
                job.id, job.kind, job.state, job.completed_units, job.total_units
            );
        }
        out.push_str("\nNotes:\n");
        for note in &self.notes {
            let _ = writeln!(&mut out, "  {note}");
        }
        out
    }
}

impl From<&Inspection> for SupportReport {
    fn from(inspection: &Inspection) -> Self {
        Self::from_inspection(inspection, &[], &[], &Redactor::new())
    }
}
