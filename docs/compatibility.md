# OpenRAID compatibility status and rules

**Status:** pre-release. OpenRAID has no supported release version, no production platform data path, and no frozen on-disk format. This page records compatibility status and the rules that will govern compatibility once the format and platforms are frozen. It is part of the [user manual](user-manual.md); current gaps are listed in [`known-limitations.md`](known-limitations.md).

## Version status

| Surface | Current status | Compatibility commitment |
| --- | --- | --- |
| OpenRAID release | No release candidate, beta, or 1.0 | None. Only `main` development is active |
| ODF on-disk format | Draft v0.1 in [`specs/odf-v1.md`](../specs/odf-v1.md) | None until the format freeze; implementations validate strictly and fail closed |
| RAID mapping semantics | Draft v0.1 in [`specs/raid-semantics.md`](../specs/raid-semantics.md) | None until format freeze |
| Control API | v1 job-method surface in [`specs/control-api.md`](../specs/control-api.md) | Version negotiation is implemented: same major, server minor greater than or equal to client minor; unknown fields rejected |
| `openraidctl` | Job and event commands over control API v1 in [`docs/openraidctl.md`](openraidctl.md) | Human summary and `--json` full response; exit codes 0/2/3/4/5 are stable for the current command set |
| Inspector output | Draft v1.0 in [`specs/inspector.md`](../specs/inspector.md) | Deterministic JSON and documented exit codes for the current schema; no cross-version guarantee yet |
| C ABI | v1.0 in [`docs/c-abi.md`](c-abi.md) | Versioned major/minor header; no release binary yet |
| Python control client | Generated from `crates/openraid-control/schema/control-v1.json` | Must match the schema; CI fails if the generated client is stale |

## Platform compatibility

| Platform | Planned data path | Current state |
| --- | --- | --- |
| Linux | `ublk` userspace block device (kernel 6.0+, io_uring) | Not implemented. CI runs the workspace and Windows-independent tests on Ubuntu |
| macOS | DriverKit software SCSI controller (ADR 0004, Proposed; macOS 27.3+) | Not implemented in production. The Phase 0 spike builds, signs, activates, and enumerates a 64 MiB virtual disk on the dedicated M1; APFS format, 16 MiB write/remount checksum verification, and `diskutil verifyVolume` pass. v1 targets Apple Silicon M-series Macs only. Distribution signing and the production adapter are pending. The Unix socket transport has a macOS peer-credential path tested locally when available |
| Windows | x64 Storport virtual miniport | Not implemented in production. The test-signed Phase 0 Storport spike installs and serves a 16 MiB read-only RAM disk in the x64 Windows 11 VM, passes unload/reinstall and Driver Verifier; OpenRAID arrays and production signing are pending. The named-pipe control transport is tested on a Windows CI runner |

No host operating system can currently create, import, or expose an OpenRAID array. Linux, macOS, and Windows kernel and driver compatibility matrices are future qualification work. The macOS DriverKit path targets macOS 27.3 or newer; the original kext route would require kext-enabled Developer ID signing (not available to the current individual developer account) and Reduced Security from users. There is no boot support.

## Filesystem compatibility

OpenRAID is designed to expose arrays as ordinary block volumes; filesystems are provided by the host operating system. **No filesystem has been validated**, because no block volume can be exposed yet.

Planned targets:

- Linux: ext4, XFS, Btrfs, FAT/exFAT as supported by the kernel;
- macOS: APFS and HFS+;
- Windows: NTFS, ReFS, and exFAT.

These are targets, not claims. A filesystem can only be mounted on a host with a compatible filesystem driver; recognizing ODF metadata on another platform does not make a foreign filesystem mountable there. Third-party filesystems are covered by their own compatibility and recovery processes.

## On-disk format compatibility

- **ODF v1 is a draft.** The layout, validation rules, and generation rules are specified, but the format is not frozen and no array should be trusted across future draft revisions. Track the format-freeze work item for the freeze and published compatibility policy.
- **Strict validation and fail-closed behavior** are permanent compatibility rules: unknown RAID levels, unsupported versions, reserved bytes, invalid block sizes, checksum failures, and conflicting or duplicate metadata are rejected rather than guessed at.
- **Generation and copy selection** rules in [`specs/odf-v1.md`](../specs/odf-v1.md) and [`specs/array-state.md`](../specs/array-state.md) are part of the format contract: highest valid generation wins, duplicate/misplaced metadata and conflicting identities are ambiguous, and stale members never become authoritative by accident.
- **Downgrade compatibility** is not offered while the format is a draft. After the freeze, the compatibility policy will state which older readers can read newer minor revisions and how downgrades are refused.
- **Other formats** are out of scope: OpenRAID does not read, write, or convert arrays created by other products.

## RAID level and member-set compatibility

The portable core supports non-RAID, RAID 0, 1, 4, 5, 6, 6+, and 10 with 4096-byte logical blocks. The ODF superblock does not record a physical member index; member order must come from the platform's stable-identity mapping. Until the platform adapters exist, no member set can be imported on a real system and no cross-platform array exchange has been verified.

## Control API compatibility

The v1 protocol rules in [`specs/control-api.md`](../specs/control-api.md) are implemented by `openraid-control`:

- clients and servers declare `api.major` and `api.minor`; a different major or a client minor newer than the server is rejected with `unsupported_version`;
- requests are strict JSON with unknown fields rejected; malformed requests return `invalid_request`;
- every response carries the request id, API version, `ok`, and either a result or a stable error code;
- a client must reject a response whose id does not match its request;
- capabilities advertise available methods and feature flags; clients must check capabilities instead of assuming an optional method exists.

The protocol currently advertises job methods only. Adding methods requires a capability or minor-version change and corresponding schema/client regeneration. There is no network transport and no default listener.

## Upgrade and downgrade status

There is nothing to upgrade or downgrade yet: no release binaries, packages, or daemons exist. The release procedure in [`docs/release-process.md`](release-process.md) describes the future signed-tag, SBOM, checksum, and verification flow; supported-version and downgrade statements will be added when release candidates exist.
