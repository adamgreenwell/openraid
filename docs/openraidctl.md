# `openraidctl` command-line reference

**Status:** job and event commands are implemented against control API v1 and tested end to end against a live Unix-domain socket server. Inventory, plan/apply, and array-lifecycle commands are not available because the control API does not expose those methods yet (`plan_apply: false`, `inspection: false`). On Unix, `openraidd` is the local control daemon you can start (see [`openraidd.md`](openraidd.md)); the Windows named-pipe daemon host is not implemented yet, so on Windows `openraidctl` connects to a service or test server you start yourself.

## Synopsis

```text
openraidctl [global options] <command> [options]
```

Build it from the workspace with `cargo build --release -p openraid-control --bin openraidctl`, or run it with `cargo run -p openraid-control --bin openraidctl -- <args>`.

The examples below use `/run/openraid/control.sock`, the intended packaged-service location. For a daemon you start as your own user, use a private path you own such as `$XDG_RUNTIME_DIR/openraid/control.sock`; `openraidd` creates a missing parent directory with mode 0700. See [`openraidd.md`](openraidd.md).

## Global options

| Option | Meaning |
| --- | --- |
| `--json` | Print the full protocol response (id, api, ok, result, error) as pretty-printed JSON |
| `--socket <path>` | Unix-domain socket path; Unix only. Falls back to `OPENRAID_CONTROL_SOCKET` |
| `--pipe <name>` | Named-pipe name; Windows only. Falls back to `OPENRAID_CONTROL_PIPE` |
| `--now-ms <ms>` | Override the current time in milliseconds for commands that send `now_ms`; intended for scripts and tests |
| `-h`, `--help` | Print usage and exit 0 |
| `--version` | Print the version and exit 0 |

One endpoint option is required unless the matching environment variable is set. Passing `--pipe` on Unix or `--socket` on Windows is a usage error. Global options must appear before the command.

## Commands

### `capabilities`

```bash
openraidctl --socket /run/openraid/control.sock capabilities
openraidctl --json --socket /run/openraid/control.sock capabilities
```

Prints the protocol version, job kinds, methods, event-stream support, and the `plan_apply` / `inspection` capability flags.

### `job create`

```bash
openraidctl --socket /run/openraid/control.sock job create \
  --array-uuid 01010101010101010101010101010101 \
  --kind scrub --total-units 50
```

Required options: `--array-uuid` (32 hex characters, non-zero), `--kind` (`scrub`, `rebuild`, `certify`, `zero`, or `quick_zero`), and `--total-units` (non-zero). Optional throttle: `--throttle-rate <units per second>` and `--throttle-burst <units>` must be provided together, both non-zero. `now_ms` defaults to the current time unless `--now-ms` is given.

### `job get <id>`, `job list`

```bash
openraidctl --socket /run/openraid/control.sock job get 1
openraidctl --json --socket /run/openraid/control.sock job list
```

### `job start <id>`, `job pause <id>`, `job resume <id>`, `job cancel <id>`

```bash
openraidctl --socket /run/openraid/control.sock job start 1
openraidctl --now-ms 1500 --socket /run/openraid/control.sock job pause 1
openraidctl --now-ms 2000 --socket /run/openraid/control.sock job resume 1
```

### `job fail <id> --reason <text>`

```bash
openraidctl --socket /run/openraid/control.sock job fail 1 --reason "media error"
```

### `job report-progress <id> --completed-units <n>`

```bash
openraidctl --now-ms 2500 --socket /run/openraid/control.sock job report-progress 1 --completed-units 10
```

### `job available-budget <id>`

```bash
openraidctl --now-ms 2600 --socket /run/openraid/control.sock job available-budget 1
```

### `events [--after-sequence <n>] [--limit <n>]`

```bash
openraidctl --json --socket /run/openraid/control.sock events --after-sequence 0
openraidctl --json --socket /run/openraid/control.sock events --after-sequence 5 --limit 50
```

Returns a page of events with a sequence greater than the given value (default
0). `--limit` requests at most that many events (default and maximum 256; larger
values are clamped by the server, and the CLI rejects zero). The JSON result
includes `next_after_sequence` and `has_more`; pass `next_after_sequence` as the
next `--after-sequence` while `has_more` is true. Human output prints a
`more events available after sequence N` line when a page is not the last one.

### `completions <bash|zsh|fish>`

```bash
openraidctl completions bash > ~/.local/share/bash-completion/completions/openraidctl
openraidctl completions zsh > "${fpath[1]}/_openraidctl"
openraidctl completions fish > ~/.config/fish/completions/openraidctl.fish
```

The completion scripts are static and cover top-level commands and the job subcommands.

### `help`

Prints the same usage text as `--help`.

## Output

Without `--json`, successful commands print a short human-readable summary. With `--json`, the exact control API response is printed as pretty JSON on stdout, for example:

```json
{
  "id": 1,
  "api": { "major": 1, "minor": 0 },
  "ok": true,
  "result": {
    "type": "capabilities",
    "capabilities": {
      "protocol": "openraid-control",
      "api_major": 1,
      "api_minor": 0,
      "job_kinds": ["scrub", "rebuild", "certify", "zero", "quick_zero"],
      "methods": ["capabilities", "create_job", "get_job", "list_jobs", "start_job", "pause_job", "resume_job", "cancel_job", "fail_job", "report_progress", "available_budget", "list_events"],
      "event_stream": true,
      "plan_apply": false,
      "inspection": false
    }
  },
  "error": null
}
```

`--json` is the machine-readable mode: scripts should check `ok` and `error.code` rather than scrape human output. On an API error with `--json`, the response is still printed on stdout so the error body is parseable, and the process exits 5.

## Exit codes

| Code | Meaning |
| ---: | --- |
| `0` | Success; the server returned `ok: true` |
| `2` | Usage error: unknown command/option, missing or invalid argument, missing endpoint, or wrong endpoint option for the platform |
| `3` | Transport or connection error: cannot connect, connection closed, or I/O failure |
| `4` | Protocol or client error: invalid JSON or mismatched response id |
| `5` | API error: the server returned `ok: false` (for example `not_found`, `invalid_state`, `throttle_exceeded`) |

Errors are written to stderr for codes 2 to 4 and for human-readable API errors. With `--json`, API errors are in the JSON body on stdout.

## Examples

```bash
# Capabilities over a Unix socket
openraidctl --socket /run/openraid/control.sock capabilities

# Create a throttled scrub job and inspect its events as JSON
openraidctl --socket /run/openraid/control.sock job create \
  --array-uuid 01010101010101010101010101010101 \
  --kind scrub --total-units 100 --throttle-rate 10 --throttle-burst 20
openraidctl --socket /run/openraid/control.sock --now-ms 0 job start 1
openraidctl --json --socket /run/openraid/control.sock events --after-sequence 0

# Windows named pipe
openraidctl --pipe openraid-control job list
```

## Limitations

- The Unix control daemon is `openraidd` ([`openraidd.md`](openraidd.md)); it serves jobs and events from memory and is not installed by a package yet. The Windows named-pipe daemon host is not implemented; the Windows transport is a server primitive.
- Inventory, inspection, plan/apply, confirmation, and audit commands are not implemented until the control protocol exposes them.
- Job and event state lives in the connected service's memory for the current implementation; there is no reconnection, authentication beyond local peer identity, or event subscription.
- Clients trust the endpoint location. Use the daemon-owned private directory for Unix sockets (`openraidd` creates or validates a 0700 parent directory) and the documented named-pipe policy on Windows; see [`openraidd.md`](openraidd.md) and [`security-review.md`](security-review.md).
- Shell completions are static scripts generated by the binary; they do not query the server.

## Tests

`crates/openraid-control/tests/cli.rs` runs the compiled binary against a live Unix-domain socket server and covers capabilities, the create/start/progress/budget/list/events/pause/resume lifecycle, failed-job output, JSON and human API errors, usage/transport/completion exit codes, environment-based endpoint selection, and throttle flag validation. The Unix-socket tests run on Linux and macOS. `crates/openraid-control/tests/cli_windows.rs` runs the same binary against a Windows named-pipe server on the `windows-latest` CI job, covering capabilities, job creation/listing, and the `--socket` usage error.

`crates/openraid-control/tests/daemon.rs` runs the compiled `openraidd` and `openraidctl` binaries together, covering capabilities, job creation/listing, and `SIGTERM` shutdown, along with concurrency, connection limits, timeouts, socket-directory policy, and stale-socket handling.
