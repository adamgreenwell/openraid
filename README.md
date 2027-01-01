# OpenRAID

**Status: Phase 0/1 software foundation in progress. The portable core's ODF, mapping, parity, recovery, state-machine, simulator, fuzzing, and CI layers are implemented and tested; there is no runnable array engine, kernel driver, or installer yet.**

OpenRAID is a proposed free, open-source software RAID system for **Linux, macOS, and Windows**. It creates and manages redundant arrays, exposes them as ordinary block volumes, lets the operating system provide the filesystem, and makes recovery and device health first-class features.

OpenRAID is an original implementation built around the OpenRAID Disk Format (ODF v1). It does not rely on or implement another product's on-disk layout, management interfaces, branding, or licensing system.

## Why OpenRAID

Linux, macOS, and Windows each have capable native storage primitives, but users lack a common, open, health-aware RAID management layer with one documented format. OpenRAID aims to provide that layer:

- one documented on-disk format, versioned independently of the application;
- a consistent inventory, create, import, verify, rebuild, and recovery experience across all three operating systems;
- native data paths: `ublk` on Linux, a storage kext on macOS, and a Storport virtual miniport on Windows;
- safe, explicit operations built around plan → review → apply;
- no paywall, activation server, trial timer, or telemetry enabled by default.

Linux already has mature native RAID tools. OpenRAID is not a wrapper around mdadm, LVM, ZFS, or Btrfs; its reason to exist is the cross-platform open format and unified management layer.

## Read the plan

| Document | Purpose |
| --- | --- |
| [OpenRAID architecture](docs/02-openraid-architecture.md) | Compatibility boundary, domain model, data path, platform adapters, and safety model |
| [RAID mapping and parity semantics](specs/raid-semantics.md) | Level layouts, stripe rotation, capacity rules, parity equations, and recovery rules |
| [ODF v1 member layout](specs/odf-v1.md) | Superblock byte layout, copy placement, CRC32C protection, reserved regions, and generation rules |
| [Array state machine](specs/array-state.md) | Import phases, member states, availability rules, degraded-write policy, and import-evidence refusal rules |
| [Simulator model](specs/simulator.md) | Volatile-cache crash model, fault classes, seeded injection, and file-backed device behavior |
| [Write-intent journal](specs/write-intent-journal.md) | Mirrored journal slots, writer and recovery ordering, and crash-interleaving requirements |
| [Scrub and verification](specs/scrub.md) | Read-only mirror/parity verification, mismatch reporting, and unverified cases |
| [Plan and apply](specs/plan-apply.md) | Plan digests, confirmation expiry, stale-state rejection, and mutation audit |
| [Long-running jobs](specs/jobs.md) | Progress, pause/resume/cancel, throttling, checksummed checkpoints, restart restore, and events |
| [Read-only inspector](specs/inspector.md) | Member status, array summaries, fingerprint redaction, JSON output, and exit codes |
| [Maintenance jobs](specs/maintenance-jobs.md) | Certify, zero, and quick-zero semantics, device contract, and redacted support reports |
| [Control API v1](specs/control-api.md) | Versioned JSON envelope, capability discovery, job methods, error codes, and compatibility rules |
| [Development pipeline](docs/03-development-pipeline.md) | Phased workflow, testing, signing, release gates, and first tasks |
| [CI and release gates](docs/ci-release-gates.md) | Required pull-request checks, content/dependency policy, and protected release design |
| [Test plan](docs/04-test-plan.md) | Storage topologies, test layers, failure scenarios, and lab lane requirements |
| [Specification process](docs/spec-process.md) | How specifications and architecture decisions are proposed, reviewed, and versioned |
| [Architecture decisions](docs/decisions/README.md) | Accepted and proposed cross-cutting decisions |
| [Security policy](SECURITY.md) | Private vulnerability reporting, severity, triage, and coordinated disclosure |
| [Threat model](docs/threat-model.md) | Assets, trust boundaries, threat register, and review schedule |
| [C ABI v1.0](docs/c-abi.md) | Freestanding boundary, opaque handles, ownership, error codes, and threading contract |
| [Lab lanes](docs/lab-lanes.md) | Lane rules, disposable-device safety, snapshot/cleanup checklist, and register template |
| [Recovery runbooks](docs/recovery-runbooks.md) | Evidence collection and safe-first steps for failed, degraded, or ambiguous member sets |
| [Community guidelines](CODE_OF_CONDUCT.md) | Expected behavior and reporting route |
| [Contributing](CONTRIBUTING.md) | Original-work rules and contribution workflow |

## Project tracking

Delivery work is tracked in the public [OpenRAID Roadmap](https://github.com/users/adamgreenwell/projects/21) GitHub Project. The [issue backlog](https://github.com/adamgreenwell/openraid/issues) contains nine phase epics and 86 work items, each with acceptance criteria and Phase, Area, Work type, Priority, Effort, and Status fields. Project views include Backlog, Epics, and Critical Path.

## Current code

- `crates/openraid-core` — portable `no_std` mapping, capacity, range plans, GF(2^8) P/Q parity, parity and mirror recovery, CRC32C, and ODF v1 superblock encoding, decoding, and copy selection.
- `crates/openraid-core/src/state.rs` — deterministic import, clean/degraded/rebuilding/failed state machine, and degraded-write policy.
- `crates/openraid-core/src/verify.rs` — read-only scrub over a member reader, reporting mirror/parity mismatches and unverified stripes without repairing or choosing a copy.
- `crates/openraid-plan` — deterministic plan/apply engine with SHA-256 plan and world digests, short-lived digest-bound confirmations, stale-state refusal, and an audit log.
- `crates/openraid-jobs` — deterministic long-running job state with pause/resume/cancel, token-bucket throttling, checksummed checkpoints, a file-backed durable store, restart restoration, conflict prevention, and an in-memory event stream.
- `crates/openraid-inspect` — read-only `openraid-inspect` tool and library for ODF member images; reads only superblock copies, redacts full fingerprints, and never imports or writes.
- `crates/openraid-maintenance` — certify, zero, and quick-zero runners over a block-device trait, integrated with job progress and plan/apply maintenance requests; none is described as a secure erase.
- `crates/openraid-control` — versioned JSON control protocol types, an in-process job service, framed JSON, a typed Rust client, a Unix socket transport with peer-UID authentication, and a Windows named-pipe transport with peer-user token checks.
- `clients/python` — generated control client stub plus its generator/schema consistency tests.
- `crates/openraid-sim` — deterministic memory/file-backed member disks with crash, torn-write, timeout, disappearance, and seeded fault injection.
- `crates/openraid-ffi` — allocation-free C ABI with versioned header, opaque handles, caller-owned buffers, Rust boundary tests, and a freestanding static-library C smoke test.
- `tools/oracle` — independent Python oracle and deterministic conformance-vector generator.
- `specs/` — the RAID, ODF, state-machine, simulator, and write-intent specifications; see [`specs/README.md`](specs/README.md).
- `fuzz/` — cargo-fuzz targets for the ODF decoder, checksum-resealed validation, and control inputs.

Run the core tests from the repository root with `cargo test --workspace`. The full local check list is in [`CONTRIBUTING.md`](CONTRIBUTING.md).

## Proposed shape of OpenRAID 1.0

- **Platforms:** Linux (Ubuntu first), macOS, and Windows, with native packaging and unprivileged desktop/CLI clients.
- **Linux data plane:** a userspace block device through Linux's `ublk` framework (kernel 6.0 or newer, built on io_uring), avoiding a custom kernel module for the first release.
- **macOS data plane:** a storage kernel extension using IOKit and IOStorageFamily, subject to a Phase 0 signing and approval feasibility check.
- **Windows data plane:** an x64 Storport virtual miniport, with an x64 test-signing and production-signing plan.
- **Storage levels:** non-RAID single-member set, RAID 0, RAID 1, RAID 4, RAID 5, RAID 6, RAID 6+ (two dedicated parity members), and RAID 10.
- **Core operations:** create, import/attach, eject, verify/scrub, certify disk, identify/zero disk, rebuild with pause/resume/throttle, add/remove/split members, delete, and emergency read-only inspection.
- **Filesystems:** the operating system's native filesystem drivers. On Linux that means ext4, XFS, Btrfs, and FAT/exFAT as supported by the kernel; on macOS, APFS and HFS+; on Windows, NTFS/ReFS/exFAT. ODF metadata can be recognized across platforms, but a filesystem can only be mounted where the host OS has a compatible driver.
- **Control:** a versioned local control API shared by GUI, CLI, and automation. No network listener by default.
- **New format:** OpenRAID Disk Format v1 (ODF v1) is documented and versioned independently of the application.

## Work that is explicitly out of scope for the first release

- Reading, writing, or converting arrays created by other products' RAID formats.
- Booting Linux, macOS, or Windows from an OpenRAID volume.
- Acting as a wrapper around Linux mdadm, LVM, ZFS, or Btrfs. An optional read-only import path for native Linux metadata may be considered later, but it is not the OpenRAID storage engine.
- A from-scratch APFS or HFS+ implementation.
- One-click kernel-extension installation without the operating system's normal signing, approval, and security flow.

These are scope decisions, not statements that they are impossible. Each needs its own design and review.

## Licensing

Unless a file says otherwise, the project is licensed under the [Apache License 2.0](LICENSE).
