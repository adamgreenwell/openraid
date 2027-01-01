use std::path::PathBuf;
use std::process::ExitCode;

use openraid_inspect::{MemberStatus, inspect_paths, render_human, render_json};

fn usage() -> &'static str {
    "usage: openraid-inspect [--json] <member-image>...\n\
     \n\
     Read-only inspection of ODF v1 member images or devices. Reads only the\n\
     superblock copies and never imports, formats, mounts, or writes.\n\
     Exit codes: 0 report produced, 64 usage error, 65 input read error."
}

fn main() -> ExitCode {
    let mut json = false;
    let mut paths = Vec::new();
    for argument in std::env::args().skip(1) {
        match argument.as_str() {
            "--json" => json = true,
            "--help" | "-h" => {
                println!("{}", usage());
                return ExitCode::SUCCESS;
            }
            other if other.starts_with('-') => {
                eprintln!("unknown option: {other}\n\n{}", usage());
                return ExitCode::from(64);
            }
            _ => paths.push(PathBuf::from(argument)),
        }
    }
    if paths.is_empty() {
        eprintln!("{}", usage());
        return ExitCode::from(64);
    }
    let inspection = inspect_paths(&paths);
    if json {
        print!("{}", render_json(&inspection));
    } else {
        print!("{}", render_human(&inspection));
    }
    if inspection
        .members
        .iter()
        .any(|report| matches!(report.status, MemberStatus::ReadError(_)))
    {
        ExitCode::from(65)
    } else {
        ExitCode::SUCCESS
    }
}
