# OpenRAID user manual (pre-release)

**Status:** pre-release. There is no installable OpenRAID release yet: no storage service, production platform adapter, production driver, installed `openraidd`/`openraidctl` package, or desktop application ships today. The source tree includes a Unix control daemon (`openraidd`) for the job/event control API, a read-only macOS identity-mapping package (`macos/OpenRAIDIdentity`), and Phase 0 test-signed spikes for Windows Storport and macOS DriverKit. This manual documents what the source tree provides, how to use it safely, and what is not yet available. It will be expanded as the platform layers and packaging land.

> **Safety first:** OpenRAID is storage software under active development. Do not use the current source tree to write to disks that contain data you cannot lose. There is no repair tool and no supported way to create or mount an array on real disks yet. Start with the [recovery runbooks](recovery-runbooks.md) if you are investigating existing member disks.

## 1. Before you start

- **No supported release exists.** No binary package, installer, service, kernel extension, driver, or signed release artifact has been published. Builds from `main` are for development and evaluation with synthetic images.
- **Build requirements:** Rust stable **1.101.0** and Cargo (workspace edition 2024), Python 3 for the generator and client tests, and a C compiler for the C ABI smoke test. The macOS identity package also needs the Swift toolchain from Xcode on macOS 13 or newer. No nightly toolchain is required for normal builds; Miri and cargo-fuzz use nightly.
- **What CI covers:** the main test suite runs on Ubuntu, the C ABI smoke test and sanitizer run on Ubuntu, the Windows named-pipe transport runs on a Windows runner, and the macOS identity package's Swift tests run on a macOS runner. The DriverKit/system-extension spike and other macOS-only code are tested locally on the dedicated M1; the Windows Storport spike is validated in a disposable x64 Windows 11 VM, not in CI.
- **Supported host platforms today:** none as a working array system. The portable core has no OS dependencies; the Phase 0 spikes do not expose OpenRAID arrays, and production platform adapters are future work (see section 3).

## 2. Installation

There is nothing to install yet. In particular, there is no `.deb`, package repository, macOS installer or System Extension, Windows installer, systemd unit, or Windows service.

To build and test from source:

```bash
git clone https://github.com/adamgreenwell/openraid.git
cd openraid
cargo test --workspace
cargo build --release -p openraid-inspect
cargo build --release -p openraid-control --bin openraidctl
cargo build --release -p openraid-control --bin openraidd
swift test --package-path macos/OpenRAIDIdentity
```

Useful development checks (see [`CONTRIBUTING.md`](../CONTRIBUTING.md) for the full list):

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --manifest-path crates/openraid-ffi/Cargo.toml -p openraid-ffi
bash tools/ci/ffi_smoke.sh
python3 tools/ci/content_hygiene.py
cargo deny check
```

The Rust workspace builds three command-line programs: `openraid-inspect`, `openraidctl`, and the Unix control daemon `openraidd` (Windows builds of `openraidd` exit with a not-implemented message). The macOS identity package adds the Swift-built `openraid-identity` CLI. The other crates are libraries used by tests and integrators, plus the generated Python control client stub under `clients/python`.

## 3. Platforms, filesystems, and RAID levels

### Platforms

No production storage data path exists yet on any platform. The planned adapters and their Phase 0 status are:

- **Linux:** a userspace block device through the `ublk` framework (kernel 6.0 or newer, built on io_uring); no custom kernel module is planned for the first release. This lane has not been exercised yet.
- **macOS:** a DriverKit software SCSI controller under evaluation ([ADR 0004](decisions/0004-macos-driverkit-data-plane.md), Proposed), targeting macOS 27.3 or newer. A kernel extension was the original plan but requires kext-enabled Developer ID signing and Reduced Security on Apple Silicon. The [Phase 0 spike](../spikes/macos-software-scsi/README.md) activates on the dedicated M1, enumerates a 64 MiB virtual disk, and passes APFS format plus 16 MiB write/unmount/remount/checksum verification; distribution signing and the production adapter are still pending. v1 targets Apple Silicon (M-series) Macs only; Intel Macs are out of scope.
- **Windows:** an x64 Storport virtual miniport, with test-signing and production-signing plans. The test-signed [Phase 0 spike](../drivers/windows/openraid-storport/README.md) installs and serves a 16 MiB read-only RAM disk in the x64 Windows 11 VM, and passes unload/reinstall and Driver Verifier; it does not implement arrays or production signing.

Until those adapters, the storage service, and packaging exist, OpenRAID cannot create, import, expose, or mount an array on a real system. The spike disks are disposable test media, not OpenRAID volumes.

One part of the macOS read-only path exists ahead of the driver: the read-only [`macos/OpenRAIDIdentity`](../macos/OpenRAIDIdentity/README.md) package enumerates physical disks and partitions through IOKit and Disk Arbitration and maps them to stable member fingerprints (serial/WWN, capacity, and interface). It never opens device nodes or exposes arrays, and BSD names are treated only as session-local handles.

### Filesystems

OpenRAID is designed to expose arrays as ordinary block volumes and let the operating system's native filesystem driver provide the filesystem. **No filesystem has been validated with OpenRAID yet**, because no block volume can be exposed. The intended coverage in the project plan is:

- Linux: ext4, XFS, Btrfs, FAT/exFAT as supported by the kernel;
- macOS: APFS and HFS+;
- Windows: NTFS, ReFS, and exFAT.

These are planned targets, not compatibility claims. Booting from an OpenRAID volume is out of scope.

### RAID levels

The portable mapping, parity, recovery, and verification core implements:

| Level | Minimum members | Notes |
| --- | ---: | --- |
| non-RAID | 1 | Single member |
| RAID 0 | 2 | Striped, no redundancy |
| RAID 1 | 2 | Mirrored copies |
| RAID 4 | 3 | Dedicated parity member |
| RAID 5 | 3 | Rotating single parity |
| RAID 6 | 4 | Rotating P and Q parity |
| RAID 6+ | 4 | Dedicated P and Q members |
| RAID 10 | 4, even | Mirrored stripe pairs |

Logical blocks are 4096 bytes; the platform adapter is responsible for any 512-byte sector translation. Core correctness does not mean a driver can expose every level yet: platform integration of the levels is future work.

## 4. Creating and managing arrays

There is no user-facing array creation, import, mount, or rebuild flow yet. No CLI command or GUI can create an array.

The portable plan/apply engine in `crates/openraid-plan` is the future control flow:

1. **Inventory** produces a world snapshot of arrays and unassigned members.
2. **Generate a plan** for one operation: create array, delete array, erase volume, set degraded writes, certify device, zero device, quick-zero device, set protection, or remove a member.
3. **Review** the plan's warnings, affected ranges, canonical state digest, and plan digest.
4. **Confirm** within the short-lived (300 second) confirmation window; the confirmation is bound to the plan and state digests.
5. **Apply** updates the snapshot, increments the revision, and writes an audit entry. Applying a plan does not itself write to disks; a platform adapter will execute the planned ranges.

Current safeguards enforced by the engine include: stale-state and tampered-plan refusal, replay rejection, explicit confirmation, protection flags that refuse `DeleteArray`, `EraseVolume`, and `RemoveMember` until protection is explicitly disabled, and RAID 1 member removal limited to arrays that keep at least two members with all remaining members in sync. Non-RAID1 member removal/reshape is not implemented.

The world snapshot can be persisted with a CRC32C-checked encoding (`WorldSnapshot::encode_state` / `decode_state`). See [`specs/plan-apply.md`](../specs/plan-apply.md) for the full contract.

## 5. CLI and API usage

### `openraid-inspect` (available now)

`openraid-inspect` is a read-only inspector for ODF v1 member images or devices. It reads only the four 4096-byte superblock copies, reports full fingerprints only as a 4-byte prefix, and never imports, formats, mounts, or writes.

```bash
# Build once, then inspect one or more member images:
cargo build --release -p openraid-inspect
./target/release/openraid-inspect /path/to/member-a /path/to/member-b

# Stable deterministic JSON output:
./target/release/openraid-inspect --json /path/to/member-a /path/to/member-b > inspection.json
```

Exit codes: `0` report produced (including unrecognized or ambiguous members); `64` usage error; `65` at least one input could not be read. See [`specs/inspector.md`](../specs/inspector.md) for member statuses, array summaries, and limitations. The inspector does not verify data/parity consistency; a read-only scrub exists only as the library in `openraid-core`.

### Control API v1 and the Unix control daemon

A privileged storage service does not exist yet. The `openraid-control` crate provides the versioned JSON protocol, capability discovery, job methods, framing, a typed Rust client, local transports, the `openraidctl` command-line client, and (on Unix) the `openraidd` control daemon for the job and event surface. Inventory, inspection, and plan/apply commands wait for those API methods. The daemon does not create or expose arrays; it serves the in-memory job service over a private socket. See [`openraidd.md`](openraidd.md) for startup, endpoint policy, limits, timeouts, and shutdown.

- **Unix:** a Unix-domain socket with mode 0600 and peer-UID authentication (`UnixServer`, `UnixClient`).
- **Windows:** a byte-mode named pipe with a protected DACL limited to the current user and a peer-user SID check (`WindowsServer`, `WindowsClient`).

Transport framing is a 4-byte little-endian length followed by UTF-8 JSON, with a 1 MiB frame limit. Example request and response:

```json
{"id":1,"api":{"major":1,"minor":0},"method":{"type":"capabilities"}}
```

```json
{"id":1,"api":{"major":1,"minor":0},"ok":true,"result":{"type":"capabilities","capabilities":{"protocol":"openraid-control","api_major":1,"api_minor":0,"job_kinds":["scrub","rebuild","certify","zero","quick_zero"],"methods":["capabilities","create_job","get_job","list_jobs","start_job","pause_job","resume_job","cancel_job","fail_job","report_progress","available_budget","list_events"],"event_stream":true,"plan_apply":false,"inspection":false}},"error":null}
```

Capabilities currently advertise only the job methods: `plan_apply` and `inspection` are `false`, and inventory, plan/apply, inspection, and audit methods are future capability-gated additions. The service keeps jobs in memory through the portable job manager and supports scrub, rebuild, certify, zero, and quick-zero job kinds with pause/resume/cancel, throttle budgets, progress reporting, events, and optional file-backed checkpoints. The in-memory service enforces a 1024-job quota and retains at most 4096 events; `list_events` is paginated in pages of at most 256 events. See [`specs/control-api.md`](../specs/control-api.md) for the quota and paging contract.

A generated Python client stub is in [`clients/python/openraid_control.py`](../clients/python/openraid_control.py) (`UnixSocketTransport` + typed method wrappers). It can talk to a Unix socket served by `openraidd` or by a test server. On Windows, use the Rust client or extend the generated transport; the Windows named-pipe daemon host is not implemented. Do not expose the socket or pipe through a network proxy.

The machine-readable schema is [`crates/openraid-control/schema/control-v1.json`](../crates/openraid-control/schema/control-v1.json); regenerate the Python client with `python3 tools/control/generate_client.py` after changing it. See [`specs/control-api.md`](../specs/control-api.md) for version negotiation, errors, and pending work.

`openraidctl` connects to a Unix socket (`--socket <path>` or `OPENRAID_CONTROL_SOCKET`) or a Windows named pipe (`--pipe <name>` or `OPENRAID_CONTROL_PIPE`) and provides `capabilities`, `job create|get|list|start|pause|resume|cancel|fail|report-progress|available-budget`, `events`, and `completions bash|zsh|fish`. It supports `--json` output, documented exit codes (`0` success, `2` usage, `3` transport, `4` protocol, `5` API error), and `--now-ms` for deterministic scripting. On Unix, start `openraidd` to serve it; the Windows named-pipe daemon host is not implemented yet. See [`docs/openraidctl.md`](openraidctl.md) for the full command reference.

### Maintenance and verify libraries (library only)

- `openraid-maintenance` implements certify, zero, and quick-zero runners over a `MaintenanceDevice` trait, integrated with job progress and plan/apply requests. None of these is a secure erase.
- `openraid-core` provides the read-only scrub/verification engine reporting mirror and parity mismatches without repairing or choosing a copy.
- `openraid-sim` provides deterministic in-memory and file-backed member disks with crash, torn-write, timeout, disappearance, and seeded fault injection for tests.

Neither maintenance nor scrub has a command-line entry point yet.

## 6. Recovery and support

Follow [`docs/recovery-runbooks.md`](recovery-runbooks.md) for failed, degraded, or ambiguous member sets. The safe default is: stop writes, unmount or quiesce the volume, and do not run repair, format, or "fix" commands. Collect inspector output as evidence before any write; a report is evidence, not a recovery decision.

For diagnostics, `openraid-inspect` reads only superblock copies and redacts the full fingerprint. The support-report redactor in `openraid-inspect` (`SupportRedactor`) redacts known serials, path-like tokens, credentials, and private-key blocks from free text. Review any report before sharing it; redaction is best-effort.

## 7. Known limitations and compatibility

See [`docs/known-limitations.md`](known-limitations.md) for the current list of missing platform and safety capabilities, and [`docs/compatibility.md`](compatibility.md) for platform, filesystem, format, and upgrade compatibility status and rules.

## 8. Getting help

- Search or open an issue in the [OpenRAID repository](https://github.com/adamgreenwell/openraid/issues).
- Report vulnerabilities privately as described in [`SECURITY.md`](../SECURITY.md); do not open a public issue for a suspected vulnerability.
- Contribution and original-work rules are in [`CONTRIBUTING.md`](../CONTRIBUTING.md).
