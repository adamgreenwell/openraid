# OpenRAID known limitations

**Status:** pre-release. This page lists what OpenRAID cannot do today and which capabilities are designed but not implemented. It is part of the [user manual](user-manual.md). Entries are removed or updated when the corresponding work lands and is verified; see [`docs/compatibility.md`](compatibility.md) for compatibility commitments.

## Release and installation

- There is no OpenRAID release candidate, beta, or 1.0. No packaged binary, installer, package repository, or supported build is published.
- There is no privileged daemon or system service, no systemd unit, no Windows service, and no macOS helper or System Extension packaging.
- There is no `openraidctl` command, Linux desktop client, macOS app, or Windows desktop client. For the Linux desktop decision and scope, see [ADR 0003](decisions/0003-linux-desktop-toolkit.md).
- The Rust workspace builds `openraid-inspect`, `openraidctl`, and the Unix control daemon `openraidd`. `openraidctl` covers only the job and event methods the control API advertises; inventory, inspection, plan/apply, and array lifecycle commands do not exist yet. The macOS identity package adds the Swift-built `openraid-identity` CLI.
- No signing key is configured and no signed tag, signed manifest, or signed package exists. The release procedure documents the gates in [`release-process.md`](release-process.md); package and binary reproducibility has not been verified because no packages are built.

## Platform data paths

- No production platform adapter or driver exists. Phase 0 spikes exist for Windows (a test-signed root-enumerated 16 MiB read-only RAM disk on Storport, validated in the x64 Windows 11 VM) and macOS (a DriverKit software SCSI controller under evaluation on macOS 27.3+, whose 64 MiB RAM-backed LUN passes APFS format and 16 MiB write/remount checksum validation on the dedicated M1; v1 targets Apple Silicon M-series Macs only). Linux `ublk` remains planned, and none of the spikes exposes an OpenRAID array or production data path.
- No array can be created, imported, exposed as a block device, mounted, or rebuilt on a real system.
- The platform feasibility gates are not complete: Linux `ublk` on a target kernel has not been exercised in this repository; the Windows spike is a RAM disk without OpenRAID arrays or filesystem validation; the macOS spike passes APFS format and read/write validation on its 64 MiB RAM disk, but its distribution entitlement, supervised GUI removal check, and production adapter remain pending.
- The Windows driver signing route, planned support matrix, and uninstall policy are documented in [`windows-driver-signing.md`](windows-driver-signing.md); a test-signed Phase 0 spike is validated in the x64 VM, but no production Windows driver, Partner Center signing account, EV certificate, or installer exists yet.
- macOS member identity mapping is implemented as a read-only Swift package and `openraid-identity` CLI under [`macos/OpenRAIDIdentity`](../macos/OpenRAIDIdentity/README.md): IOKit/Disk Arbitration enumeration, serial/WWN/capacity/interface identity, canonical SHA-256 fingerprinting, duplicate detection, and BSD-object-to-member resolution. Only the internal Apple Fabric disk has been exercised live on macOS; external/SAS hardware and integration into a helper, daemon, or adapter remain pending. It does not expose or mount arrays.
- No virtual-machine integration suite, physical hardware validation, or lab-lane evidence exists yet. Linux, macOS, Windows, and hardware compatibility matrices are future work.
- The main CI suite runs on Ubuntu; Windows named-pipe tests run on a Windows runner; the macOS identity package's Swift tests run on a macOS runner. The DriverKit/system-extension spike and other macOS-only code are tested locally on the dedicated M1.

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
- A Unix control daemon (`openraidd`) serves the job/event API over a private Unix-domain socket with a bounded concurrent accept loop, connection and request deadlines, and graceful shutdown (see [`openraidd.md`](openraidd.md)). There is no Windows named-pipe daemon host yet; the Windows transport remains a library primitive, and Windows service integration is tracked by #68 and #82. No service installer or systemd unit exists for `openraidd`; the macOS storage helper has a development LaunchDaemon plist and install/remove scripts (#98), not a shipped installer.
- The daemon keeps jobs and events in memory only; a restart loses them. There is no request persistence/deduplication, reconnection, streaming event subscription, or daemon checkpoint store. Job/event resource quotas (1024 jobs, 4096 events) and 256-event pagination are enforced.
- Clients trust the local endpoint location. `openraidd` creates or validates a private 0700 parent directory, refuses shared or symlinked directories, refuses to replace a live socket, and removes the socket on clean shutdown; `openraidctl` verifies socket ownership and mode. Client endpoint trust is documented in [`specs/control-api.md`](../specs/control-api.md) and [`openraidd.md`](openraidd.md). The Windows pipe uses a current-user-only DACL and first-instance flag.
- The generated Python client supports Unix-domain sockets only; a Windows named-pipe transport for Python is not generated. The Rust client supports both.
- There is no request persistence/deduplication or network transport. The control surface is local-only by design; the Unix daemon applies idle/request/write timeouts and a per-connection limit.

## Security and supply chain

- The [security review record](security-review.md) covers the implemented software-only components, including the Unix control daemon and its logging. The platform-layer review for the storage adapters, drivers, installers, update paths, and signing infrastructure is pending because those components do not exist; the Windows named-pipe daemon host is also still pending service integration.
- SR-01 through SR-04 are fixed in the reviewed scope; no Critical or High findings were identified.
- There is no auto-update feature, telemetry, or notification/email integration. Update and notification paths are out of scope until designed and reviewed.
- Branch protection, tag protection, and the protected release environment are maintainer repository settings that are not represented in source control and are not yet verified as enabled.

## Compatibility summary

See [`docs/compatibility.md`](compatibility.md) for the detailed platform, filesystem, format, and API compatibility status. In short: no on-disk format freeze, no platform data path, no validated filesystem, and no supported release version yet.
