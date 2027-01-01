# OpenRAID known limitations

**Status:** pre-release. This page lists what OpenRAID cannot do today and which capabilities are designed but not implemented. It is part of the [user manual](user-manual.md). Entries are removed or updated when the corresponding work lands and is verified; see [`docs/compatibility.md`](compatibility.md) for compatibility commitments.

## Release and installation

- There is no OpenRAID release candidate, beta, or 1.0. No packaged binary, installer, package repository, or supported build is published.
- There is no privileged daemon or system service, no systemd unit, no Windows service, and no macOS helper or System Extension packaging.
- There is no `openraidctl` command, Linux desktop client, macOS app, or Windows desktop client. For the Linux desktop decision and scope, see [ADR 0003](decisions/0003-linux-desktop-toolkit.md).
- The workspace builds two command-line programs: `openraid-inspect` and `openraidctl`. `openraidctl` covers only the job and event methods the control API advertises; inventory, inspection, plan/apply, and array lifecycle commands do not exist yet.
- No signing key is configured and no signed tag, signed manifest, or signed package exists. The release procedure documents the gates in [`release-process.md`](release-process.md); package and binary reproducibility has not been verified because no packages are built.

## Platform data paths

- No platform adapter or driver exists. Linux `ublk`, the macOS DriverKit software SCSI controller (under evaluation, macOS 27.3+), and the Windows Storport miniport are planned, not implemented.
- No array can be created, imported, exposed as a block device, mounted, or rebuilt on a real system.
- No platform feasibility gate has been completed: Linux `ublk` on a target kernel and Windows test-signing have not been exercised in this repository. The macOS DriverKit spike is provisioned, signed with development profiles, and reaches the system-approval stage on the dedicated M1, but the virtual disk has not yet been exercised end to end and the distribution entitlement is pending.
- The Windows driver signing route, planned support matrix, and uninstall policy are documented in [`windows-driver-signing.md`](windows-driver-signing.md); no Windows Partner Center signing account, EV certificate, driver, or installer exists yet.
- No virtual-machine integration suite, physical hardware validation, or lab-lane evidence exists yet. Linux, macOS, Windows, and hardware compatibility matrices are future work.
- The main CI suite runs on Ubuntu; Windows named-pipe tests run on a Windows runner. macOS code paths are not continuously exercised in CI.

## Arrays and operations

- Plan/apply is a library (`crates/openraid-plan`), not a user-facing workflow. There is no inventory, review UI, confirmation prompt, or execution against real devices.
- Applying a plan updates the in-memory/persisted world snapshot and audit log; it does not itself write to disks. Executing planned ranges belongs to the future platform adapter.
- Member removal is implemented only for RAID 1, and only when at least two members remain and all remaining members are in sync. Adding members and reshaping other levels are not implemented.
- Import, attach/eject, rebuild execution on devices, split-brain resolution, add-member, and filesystem formatting flows are not implemented. The core state machine and job manager provide portable pieces, not an operational array engine.
- The write-intent journal design exists in [`specs/write-intent-journal.md`](../specs/write-intent-journal.md), but the journal codec and driver recovery implementation do not exist.
- The ODF v1 format is a draft. There is no format freeze or on-disk compatibility commitment yet (tracked by the format-freeze work item).
- The portable core supports non-RAID, RAID 0, 1, 4, 5, 6, 6+, and 10 mapping/parity/recovery with 4096-byte logical blocks. This is library-level correctness; no platform exposes these levels yet.

## Verification, maintenance, and recovery

- Scrub/verification is a library in `openraid-core`; it has no command-line entry point and is not integrated into a daemon or driver.
- Certify, zero, and quick-zero are library runners over a `MaintenanceDevice` trait, integrated with job progress and plan/apply requests. None is a secure erase, and none has a command-line entry point.
- `openraid-inspect` is read-only and reads only the four superblock copies. It does not verify data or parity consistency, does not identify foreign formats, and cannot determine physical member order or missing member slots from metadata alone.
- Recovery is manual and evidence-first. There is no automated repair, rebuild, or metadata rewrite tool; follow [`recovery-runbooks.md`](recovery-runbooks.md) and keep the array read-only until a reviewed plan exists.
- Support-report redaction is best-effort on free text. Review diagnostics before sharing them.

## Filesystems

- No filesystem has been validated with OpenRAID because no block volume can be exposed.
- Planned coverage is ext4, XFS, Btrfs, and FAT/exFAT on Linux; APFS and HFS+ on macOS; NTFS/ReFS/exFAT on Windows. These are targets, not claims.
- Booting from an OpenRAID volume is out of scope.
- Cross-platform metadata recognition does not imply a filesystem can be mounted on every host: the host OS must have a compatible filesystem driver.

## Control API and clients

- Control API v1 currently exposes job methods only. Capability discovery reports `plan_apply: false` and `inspection: false`; inventory, inspection, plan/apply, confirmations, and audit methods are not implemented.
- There is no daemon that listens on a socket or named pipe. The Unix socket and Windows named-pipe transports and the in-process job service are library primitives.
- Transport primitives serve one connection at a time and provide no reconnection, concurrency, or streaming event subscription. Job/event resource quotas and event pagination are open findings tracked by issue #96.
- Clients trust the local endpoint location. A private daemon socket directory, Windows pipe first-instance policy, and documented client endpoint trust are tracked by issue #97.
- The generated Python client supports Unix-domain sockets only; a Windows named-pipe transport for Python is not generated. The Rust client supports both.
- There is no request persistence/deduplication, timeout policy, or network transport. The control surface is local-only by design.

## Security and supply chain

- The [security review record](security-review.md) covers the implemented software-only components only. The platform-layer review for the daemon, adapters, drivers, installers, update paths, and signing infrastructure is pending because those components do not exist.
- SR-02, SR-03, and SR-04 remain open for the daemon integration; no Critical or High findings were identified in the reviewed scope.
- There is no auto-update feature, telemetry, or notification/email integration. Update and notification paths are out of scope until designed and reviewed.
- Branch protection, tag protection, and the protected release environment are maintainer repository settings that are not represented in source control and are not yet verified as enabled.

## Compatibility summary

See [`docs/compatibility.md`](compatibility.md) for the detailed platform, filesystem, format, and API compatibility status. In short: no on-disk format freeze, no platform data path, no validated filesystem, and no supported release version yet.
