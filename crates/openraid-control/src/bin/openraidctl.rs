//! `openraidctl` — scriptable command-line client for the OpenRAID control API.
//!
//! The current control API advertises job methods only (`plan_apply` and
//! `inspection` are false). This binary therefore exposes capabilities, job,
//! and event commands; inventory, plan/apply, and array lifecycle commands
//! arrive with those API methods.

use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use openraid_control::{
    ClientError, ClientTransport, ControlClient, EventKindView, JobKindName, JobStateView, Method,
    Response, ResultBody, ThrottleSpec,
};

const USAGE: &str = "\
usage: openraidctl [global options] <command> [options]

Global options:
  --json                  Emit the full response as JSON
  --socket <path>         Unix-domain socket path (Unix; or OPENRAID_CONTROL_SOCKET)
  --pipe <name>           Named pipe name (Windows; or OPENRAID_CONTROL_PIPE)
  --now-ms <ms>           Override the current time for commands that take now_ms
  -h, --help              Show this help
  --version               Show the version

Commands:
  capabilities
  job create --array-uuid <32 hex> --kind <scrub|rebuild|certify|zero|quick_zero>
             --total-units <n> [--throttle-rate <n> --throttle-burst <n>]
  job get <id>
  job list
  job start <id>
  job pause <id>
  job resume <id>
  job cancel <id>
  job fail <id> --reason <text>
  job report-progress <id> --completed-units <n>
  job available-budget <id>
  events [--after-sequence <n>] [--limit <n>]
  completions <bash|zsh|fish>

Exit codes:
  0  success
  2  usage error
  3  transport or connection error
  4  protocol or client error
  5  API error (the server returned ok=false)";

const VERSION: &str = env!("CARGO_PKG_VERSION");

struct CliError {
    code: u8,
    message: String,
}

impl CliError {
    fn usage(message: impl Into<String>) -> Self {
        Self {
            code: 2,
            message: message.into(),
        }
    }

    fn transport(message: impl Into<String>) -> Self {
        Self {
            code: 3,
            message: message.into(),
        }
    }

    fn protocol(message: impl Into<String>) -> Self {
        Self {
            code: 4,
            message: message.into(),
        }
    }
}

struct Options {
    json: bool,
    socket: Option<String>,
    pipe: Option<String>,
    now_ms: Option<u64>,
    command: Vec<String>,
}

fn parse_u64(value: &str, name: &str) -> Result<u64, CliError> {
    value.parse::<u64>().map_err(|_| {
        CliError::usage(format!(
            "{name} must be a non-negative integer, got {value:?}"
        ))
    })
}

fn take_value(args: &[String], index: &mut usize, flag: &str) -> Result<String, CliError> {
    *index += 1;
    args.get(*index)
        .cloned()
        .ok_or_else(|| CliError::usage(format!("{flag} requires a value")))
}

fn parse_global(args: &[String]) -> Result<Option<Options>, CliError> {
    let mut options = Options {
        json: false,
        socket: None,
        pipe: None,
        now_ms: None,
        command: Vec::new(),
    };
    let mut index = 0;
    while index < args.len() {
        let argument = args[index].as_str();
        match argument {
            "--json" => options.json = true,
            "--socket" => options.socket = Some(take_value(args, &mut index, "--socket")?),
            "--pipe" => options.pipe = Some(take_value(args, &mut index, "--pipe")?),
            "--now-ms" => {
                let value = take_value(args, &mut index, "--now-ms")?;
                options.now_ms = Some(parse_u64(&value, "--now-ms")?);
            }
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(None);
            }
            "--version" => {
                println!("openraidctl {VERSION}");
                return Ok(None);
            }
            other if other.starts_with('-') => {
                return Err(CliError::usage(format!("unknown option: {other}")));
            }
            _ => {
                options.command = args[index..].to_vec();
                return Ok(Some(options));
            }
        }
        index += 1;
    }
    Err(CliError::usage("missing command"))
}

fn resolve_now(options: &Options) -> Result<u64, CliError> {
    if let Some(value) = options.now_ms {
        return Ok(value);
    }
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| CliError::protocol("system clock is before the Unix epoch"))?;
    Ok(elapsed.as_millis() as u64)
}

fn parse_kind(value: &str) -> Result<JobKindName, CliError> {
    match value {
        "scrub" => Ok(JobKindName::Scrub),
        "rebuild" => Ok(JobKindName::Rebuild),
        "certify" => Ok(JobKindName::Certify),
        "zero" => Ok(JobKindName::Zero),
        "quick_zero" => Ok(JobKindName::QuickZero),
        other => Err(CliError::usage(format!(
            "unknown job kind: {other} (expected scrub, rebuild, certify, zero, or quick_zero)"
        ))),
    }
}

fn parse_id(args: &[String], command: &str) -> Result<u64, CliError> {
    let Some(value) = args.first() else {
        return Err(CliError::usage(format!("{command} requires a job id")));
    };
    parse_u64(value, "job id")
}

fn parse_job(options: &Options) -> Result<Method, CliError> {
    let args = &options.command;
    let Some(subcommand) = args.get(1).map(String::as_str) else {
        return Err(CliError::usage(
            "job requires a subcommand: create, get, list, start, pause, resume, cancel, fail, report-progress, or available-budget",
        ));
    };
    let rest = &args[2..];
    match subcommand {
        "create" => {
            let mut array_uuid: Option<String> = None;
            let mut kind: Option<JobKindName> = None;
            let mut total_units: Option<u64> = None;
            let mut throttle_rate: Option<u64> = None;
            let mut throttle_burst: Option<u64> = None;
            let mut index = 0;
            while index < rest.len() {
                match rest[index].as_str() {
                    "--array-uuid" => {
                        array_uuid = Some(take_value(rest, &mut index, "--array-uuid")?)
                    }
                    "--kind" => kind = Some(parse_kind(&take_value(rest, &mut index, "--kind")?)?),
                    "--total-units" => {
                        let value = take_value(rest, &mut index, "--total-units")?;
                        total_units = Some(parse_u64(&value, "--total-units")?);
                    }
                    "--throttle-rate" => {
                        let value = take_value(rest, &mut index, "--throttle-rate")?;
                        throttle_rate = Some(parse_u64(&value, "--throttle-rate")?);
                    }
                    "--throttle-burst" => {
                        let value = take_value(rest, &mut index, "--throttle-burst")?;
                        throttle_burst = Some(parse_u64(&value, "--throttle-burst")?);
                    }
                    other => {
                        return Err(CliError::usage(format!(
                            "unknown option for job create: {other}"
                        )));
                    }
                }
                index += 1;
            }
            let throttle = match (throttle_rate, throttle_burst) {
                (Some(units_per_second), Some(burst_units)) => Some(ThrottleSpec {
                    units_per_second,
                    burst_units,
                }),
                (None, None) => None,
                _ => {
                    return Err(CliError::usage(
                        "--throttle-rate and --throttle-burst must be provided together",
                    ));
                }
            };
            let array_uuid = array_uuid
                .ok_or_else(|| CliError::usage("job create requires --array-uuid <32 hex>"))?;
            let kind = kind.ok_or_else(|| CliError::usage("job create requires --kind"))?;
            let total_units =
                total_units.ok_or_else(|| CliError::usage("job create requires --total-units"))?;
            Ok(Method::CreateJob {
                array_uuid,
                kind,
                total_units,
                throttle,
                now_ms: resolve_now(options)?,
            })
        }
        "get" => Ok(Method::GetJob {
            job: parse_id(rest, "job get")?,
        }),
        "list" => {
            if !rest.is_empty() {
                return Err(CliError::usage("job list takes no arguments"));
            }
            Ok(Method::ListJobs)
        }
        "start" => Ok(Method::StartJob {
            job: parse_id(rest, "job start")?,
            now_ms: resolve_now(options)?,
        }),
        "pause" => Ok(Method::PauseJob {
            job: parse_id(rest, "job pause")?,
            now_ms: resolve_now(options)?,
        }),
        "resume" => Ok(Method::ResumeJob {
            job: parse_id(rest, "job resume")?,
            now_ms: resolve_now(options)?,
        }),
        "cancel" => Ok(Method::CancelJob {
            job: parse_id(rest, "job cancel")?,
            now_ms: resolve_now(options)?,
        }),
        "fail" => {
            let job = parse_id(rest, "job fail")?;
            let mut reason: Option<String> = None;
            let mut index = 1;
            while index < rest.len() {
                match rest[index].as_str() {
                    "--reason" => reason = Some(take_value(rest, &mut index, "--reason")?),
                    other => {
                        return Err(CliError::usage(format!(
                            "unknown option for job fail: {other}"
                        )));
                    }
                }
                index += 1;
            }
            let reason =
                reason.ok_or_else(|| CliError::usage("job fail requires --reason <text>"))?;
            Ok(Method::FailJob {
                job,
                reason,
                now_ms: resolve_now(options)?,
            })
        }
        "report-progress" => {
            let job = parse_id(rest, "job report-progress")?;
            let mut completed_units: Option<u64> = None;
            let mut index = 1;
            while index < rest.len() {
                match rest[index].as_str() {
                    "--completed-units" => {
                        let value = take_value(rest, &mut index, "--completed-units")?;
                        completed_units = Some(parse_u64(&value, "--completed-units")?);
                    }
                    other => {
                        return Err(CliError::usage(format!(
                            "unknown option for job report-progress: {other}"
                        )));
                    }
                }
                index += 1;
            }
            let completed_units = completed_units.ok_or_else(|| {
                CliError::usage("job report-progress requires --completed-units <n>")
            })?;
            Ok(Method::ReportProgress {
                job,
                completed_units,
                now_ms: resolve_now(options)?,
            })
        }
        "available-budget" => Ok(Method::AvailableBudget {
            job: parse_id(rest, "job available-budget")?,
            now_ms: resolve_now(options)?,
        }),
        other => Err(CliError::usage(format!("unknown job subcommand: {other}"))),
    }
}

fn parse_events(options: &Options) -> Result<Method, CliError> {
    let rest = &options.command[1..];
    let mut after_sequence = 0u64;
    let mut limit: Option<u32> = None;
    let mut index = 0;
    while index < rest.len() {
        match rest[index].as_str() {
            "--after-sequence" => {
                let value = take_value(rest, &mut index, "--after-sequence")?;
                after_sequence = parse_u64(&value, "--after-sequence")?;
            }
            "--limit" => {
                let value = take_value(rest, &mut index, "--limit")?;
                let parsed = parse_u64(&value, "--limit")?;
                if parsed == 0 || parsed > u32::MAX as u64 {
                    return Err(CliError::usage("--limit must be between 1 and 4294967295"));
                }
                limit = Some(parsed as u32);
            }
            other => {
                return Err(CliError::usage(format!(
                    "unknown option for events: {other}"
                )));
            }
        }
        index += 1;
    }
    Ok(Method::ListEvents {
        after_sequence,
        limit,
    })
}

fn parse_method(options: &Options) -> Result<Method, CliError> {
    match options.command.first().map(String::as_str) {
        Some("capabilities") => {
            if options.command.len() > 1 {
                return Err(CliError::usage("capabilities takes no arguments"));
            }
            Ok(Method::Capabilities)
        }
        Some("job") => parse_job(options),
        Some("events") => parse_events(options),
        Some(other) => Err(CliError::usage(format!("unknown command: {other}"))),
        None => Err(CliError::usage("missing command")),
    }
}

fn state_text(state: &JobStateView) -> String {
    match state {
        JobStateView::Queued => "queued".to_string(),
        JobStateView::Running => "running".to_string(),
        JobStateView::Paused => "paused".to_string(),
        JobStateView::Cancelled => "cancelled".to_string(),
        JobStateView::Completed => "completed".to_string(),
        JobStateView::Failed { reason } => format!("failed ({reason})"),
    }
}

fn kind_text(kind: &JobKindName) -> &'static str {
    match kind {
        JobKindName::Scrub => "scrub",
        JobKindName::Rebuild => "rebuild",
        JobKindName::Certify => "certify",
        JobKindName::Zero => "zero",
        JobKindName::QuickZero => "quick_zero",
    }
}

fn event_text(event: &EventKindView) -> String {
    match event {
        EventKindView::Created => "created".to_string(),
        EventKindView::Started => "started".to_string(),
        EventKindView::Progress {
            completed_units,
            total_units,
        } => format!("progress {completed_units}/{total_units}"),
        EventKindView::Paused => "paused".to_string(),
        EventKindView::Resumed => "resumed".to_string(),
        EventKindView::Cancelled => "cancelled".to_string(),
        EventKindView::Completed => "completed".to_string(),
        EventKindView::Failed { reason } => format!("failed ({reason})"),
        EventKindView::Restored { paused } => {
            format!("restored (paused={paused})")
        }
    }
}

fn render_job(job: &openraid_control::JobView) -> String {
    let throttle = match &job.throttle {
        Some(throttle) => format!(
            " throttle={}/s burst={}",
            throttle.units_per_second, throttle.burst_units
        ),
        None => String::new(),
    };
    format!(
        "job {}: {} on {} state={} completed={}/{} available_tokens={}{}",
        job.id,
        kind_text(&job.kind),
        job.array_uuid,
        state_text(&job.state),
        job.completed_units,
        job.total_units,
        job.available_tokens,
        throttle
    )
}

fn render_human(response: &Response) {
    match response.result.as_ref() {
        Some(ResultBody::Capabilities { capabilities }) => {
            println!(
                "protocol: {} {}.{}",
                capabilities.protocol, capabilities.api_major, capabilities.api_minor
            );
            println!(
                "job kinds: {}",
                capabilities
                    .job_kinds
                    .iter()
                    .map(kind_text)
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            println!("methods: {}", capabilities.methods.join(", "));
            println!("event stream: {}", capabilities.event_stream);
            println!("plan/apply: {}", capabilities.plan_apply);
            println!("inspection: {}", capabilities.inspection);
        }
        Some(ResultBody::Job { job }) => println!("{}", render_job(job)),
        Some(ResultBody::Jobs { jobs }) => {
            if jobs.is_empty() {
                println!("no jobs");
            }
            for job in jobs {
                println!("{}", render_job(job));
            }
        }
        Some(ResultBody::Events {
            events,
            next_after_sequence,
            has_more,
        }) => {
            if events.is_empty() {
                println!("no events");
            }
            for event in events {
                println!(
                    "#{} at {}ms job {} ({}): {}",
                    event.sequence,
                    event.timestamp_ms,
                    event.job_id,
                    kind_text(&event.kind),
                    event_text(&event.event)
                );
            }
            if *has_more {
                println!("more events available after sequence {next_after_sequence}");
            }
        }
        Some(ResultBody::Budget { allowed_units }) => println!("allowed units: {allowed_units}"),
        None => println!("ok"),
    }
}

fn execute<T: ClientTransport>(
    transport: T,
    options: &Options,
    method: Method,
) -> Result<ExitCode, CliError> {
    let mut client = ControlClient::new(transport);
    let response = match client.call(method) {
        Ok(response) => response,
        Err(ClientError::Transport(error)) => return Err(CliError::transport(error.to_string())),
        Err(ClientError::Protocol(message)) => return Err(CliError::protocol(message)),
    };
    if options.json {
        let text = serde_json::to_string_pretty(&response)
            .map_err(|error| CliError::protocol(error.to_string()))?;
        println!("{text}");
    }
    if response.ok {
        if !options.json {
            render_human(&response);
        }
        Ok(ExitCode::SUCCESS)
    } else {
        if !options.json {
            match &response.error {
                Some(error) => {
                    let code = match serde_json::to_value(error.code) {
                        Ok(serde_json::Value::String(code)) => code,
                        _ => "internal".to_string(),
                    };
                    eprintln!("error {code}: {}", error.message);
                }
                None => eprintln!("error: request failed without an error body"),
            }
        }
        Ok(ExitCode::from(5))
    }
}

const BASH_COMPLETIONS: &str = r#"_openraidctl() {
    local cur prev
    COMPREPLY=()
    cur="${COMP_WORDS[COMP_CWORD]}"
    prev="${COMP_WORDS[COMP_CWORD-1]}"
    case "$prev" in
        --socket|--pipe) return 0 ;;
    esac
    if [[ "$cur" == -* ]]; then
        COMPREPLY=( $(compgen -W "--json --socket --pipe --now-ms --help --version" -- "$cur") )
    elif [[ ${COMP_CWORD} -eq 1 ]]; then
        COMPREPLY=( $(compgen -W "capabilities job events completions help" -- "$cur") )
    elif [[ "${COMP_WORDS[1]}" == "job" && ${COMP_CWORD} -eq 2 ]]; then
        COMPREPLY=( $(compgen -W "create get list start pause resume cancel fail report-progress available-budget" -- "$cur") )
    elif [[ "${COMP_WORDS[1]}" == "completions" && ${COMP_CWORD} -eq 2 ]]; then
        COMPREPLY=( $(compgen -W "bash zsh fish" -- "$cur") )
    fi
}
complete -F _openraidctl openraidctl
"#;

const ZSH_COMPLETIONS: &str = r#"#compdef openraidctl

_openraidctl() {
    local -a commands
    commands=(
        'capabilities:Show protocol capabilities'
        'job:Create and control jobs'
        'events:List job events'
        'completions:Generate shell completions'
        'help:Show usage'
    )
    _arguments \
        '--json[Emit JSON]' \
        '--socket[Unix-domain socket path]:path:' \
        '--pipe[Named pipe name]:name:' \
        '--now-ms[Override current time in milliseconds]:ms:' \
        '--help[Show help]' \
        '--version[Show version]' \
        '1:command:->command' \
        '*::arg:->args'
    case $state in
        command) _describe 'command' commands ;;
        args)
            case $words[1] in
                job) _values 'job command' create get list start pause resume cancel fail report-progress available-budget ;;
                completions) _values 'shell' bash zsh fish ;;
            esac
            ;;
    esac
}

_openraidctl "$@"
"#;

const FISH_COMPLETIONS: &str = r#"complete -c openraidctl -f
complete -c openraidctl -n __fish_use_subcommand -a capabilities -d 'Show protocol capabilities'
complete -c openraidctl -n __fish_use_subcommand -a job -d 'Create and control jobs'
complete -c openraidctl -n __fish_use_subcommand -a events -d 'List job events'
complete -c openraidctl -n __fish_use_subcommand -a completions -d 'Generate shell completions'
complete -c openraidctl -n '__fish_seen_subcommand_from job' -a 'create get list start pause resume cancel fail report-progress available-budget'
complete -c openraidctl -n '__fish_seen_subcommand_from completions' -a 'bash zsh fish'
complete -c openraidctl -l json -d 'Emit JSON'
complete -c openraidctl -l socket -d 'Unix-domain socket path' -r
complete -c openraidctl -l pipe -d 'Named pipe name' -r
complete -c openraidctl -l now-ms -d 'Override current time in milliseconds' -r
complete -c openraidctl -l help -s h -d 'Show help'
complete -c openraidctl -l version -d 'Show version'
"#;

fn print_completions(shell: Option<&str>) -> Result<ExitCode, CliError> {
    match shell {
        Some("bash") => print!("{BASH_COMPLETIONS}"),
        Some("zsh") => print!("{ZSH_COMPLETIONS}"),
        Some("fish") => print!("{FISH_COMPLETIONS}"),
        Some(other) => {
            return Err(CliError::usage(format!(
                "unknown shell: {other} (expected bash, zsh, or fish)"
            )));
        }
        None => {
            return Err(CliError::usage(
                "completions requires a shell: bash, zsh, or fish",
            ));
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn run(args: &[String]) -> Result<ExitCode, CliError> {
    let Some(options) = parse_global(args)? else {
        return Ok(ExitCode::SUCCESS);
    };
    if options.command.first().map(String::as_str) == Some("completions") {
        return print_completions(options.command.get(1).map(String::as_str));
    }
    if options.command.first().map(String::as_str) == Some("help") {
        println!("{USAGE}");
        return Ok(ExitCode::SUCCESS);
    }
    let method = parse_method(&options)?;

    #[cfg(unix)]
    {
        if options.pipe.is_some() {
            return Err(CliError::usage("--pipe is only supported on Windows"));
        }
        let endpoint = options
            .socket
            .clone()
            .or_else(|| std::env::var("OPENRAID_CONTROL_SOCKET").ok())
            .ok_or_else(|| {
                CliError::usage(
                    "no control endpoint: pass --socket <path> or set OPENRAID_CONTROL_SOCKET",
                )
            })?;
        let transport = openraid_control::UnixClient::connect(&endpoint).map_err(|error| {
            CliError::transport(format!("cannot connect to {endpoint}: {error}"))
        })?;
        return execute(transport, &options, method);
    }

    #[cfg(windows)]
    {
        if options.socket.is_some() {
            return Err(CliError::usage("--socket is only supported on Unix"));
        }
        let endpoint = options
            .pipe
            .clone()
            .or_else(|| std::env::var("OPENRAID_CONTROL_PIPE").ok())
            .ok_or_else(|| {
                CliError::usage(
                    "no control endpoint: pass --pipe <name> or set OPENRAID_CONTROL_PIPE",
                )
            })?;
        let transport = openraid_control::WindowsClient::connect(&endpoint).map_err(|error| {
            CliError::transport(format!("cannot connect to pipe {endpoint}: {error}"))
        })?;
        return execute(transport, &options, method);
    }

    #[allow(unreachable_code)]
    Err(CliError::usage(
        "local control transports are not supported on this platform",
    ))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("openraidctl: {}", error.message);
            ExitCode::from(error.code)
        }
    }
}
