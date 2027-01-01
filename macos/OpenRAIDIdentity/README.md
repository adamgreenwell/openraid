# OpenRAID macOS member identity mapping

**Status:** implements issue #42 — stable macOS member identity mapping for physical whole disks and their partitions, containers, and volumes. It is a read-only Swift package and command-line tool. It is not the macOS storage adapter or DriverKit extension, and it does not open device nodes or perform I/O.

## What it does

`OpenRAIDIdentity` maps macOS device and volume objects to persistent OpenRAID member identities:

- enumerates BSD-visible `IOMedia` objects through **IOKit** and classifies physical whole disks versus synthesized media (for example an APFS container backed by a partition of a physical disk);
- collects **serial** and hardware-identifier **WWN** values from the backing storage device's IOKit `Device Characteristics` / `Protocol Characteristics` dictionaries and Disk Arbitration's device GUID/SAS fields;
- collects **capacity** and block size from Disk Arbitration (`DAMediaSize`, `DAMediaBlockSize`) with IOMedia fallback;
- collects **interface identity** — protocol, physical interconnect, internal/external location, removable and solid-state flags — by merging IOKit `Protocol Characteristics` with Disk Arbitration device fields;
- maps every BSD object (`disk4s1`, a synthesized `disk6`, an APFS volume, and so on) to the physical whole disk that backs it;
- derives a 32-byte SHA-256 fingerprint from durable material only, for use as the ODF `device_fingerprint`.

BSD names are session-local handles used to correlate an observation with `/dev/diskN` during this boot. They are never identity material and are not part of the fingerprint. The same is true for bus names/paths, device paths, appearance time, media UUIDs, and volume UUIDs.

## Identity rules

A member is **import-eligible** only when all of the following hold:

1. **Stable:** at least one durable hardware identifier is present (a serial number, a WWN/NGUID/SAS address/device GUID, or both), and capacity is non-zero. Without either identifier the stability is `unstable_no_hardware_identifier`; with a zero/unknown capacity it is `unstable_invalid_capacity`. Unstable disks still appear in the inventory for diagnostics, but have no fingerprint and are not proposed for import.
2. **Unique:** no other observed physical whole disk shares its fingerprint, serial, or WWN. Duplicate values are reported in `conflicts`, and every member involved is marked `conflict` and is not import-eligible.

The fingerprint uses SHA-256 over a canonical, length-prefixed encoding documented on `IdentityFingerprint` (`Sources/OpenRAIDIdentity/Identity.swift`). Version 1 material is:

1. domain `openraid.macos.identity.v1`
2. normalized serial, upper-cased (empty when absent)
3. normalized WWN, lower-case hex (empty when absent)
4. capacity in bytes, 8-byte big-endian
5. protocol, upper-cased (empty when absent)
6. interconnect, upper-cased (empty when absent)
7. location, upper-cased (empty when absent)

Each text field is a 4-byte big-endian UTF-8 byte count followed by the bytes. Excluded from the material: BSD name, bus/device/media paths, appearance time, media and volume UUIDs, model/revision, medium type, and block size. The model, revision, medium type, and block size are still reported for diagnostics.

Serial numbers are trimmed and stripped of control characters; case is preserved for display and normalized in the fingerprint. WWN-class values accept `0x`, colon, dash, space, and underscore separators and normalize to 8–64 lowercase hex digits; values that are not valid hexadecimal identifiers are treated as absent. Interface and device text is trimmed and bounded.

### Why this is stable

- A reboot or controller re-enumeration that changes `disk4` to `disk12` does not change the fingerprint.
- Moving a device to a different port or changing its bus number/path does not change the fingerprint.
- Reformatting a volume, changing a media UUID/volume UUID, or changing the block size does not change the fingerprint.
- Changing serial/WWN, capacity, protocol, interconnect, or location does change the fingerprint, as do different devices.
- The same hardware ID appearing on two attached devices is refused rather than guessed.

## Command-line tool

```bash
swift run --package-path macos/OpenRAIDIdentity openraid-identity inventory
swift run --package-path macos/OpenRAIDIdentity openraid-identity inventory --json
swift run --package-path macos/OpenRAIDIdentity openraid-identity resolve disk0s1
swift run --package-path macos/OpenRAIDIdentity openraid-identity resolve disk0s1 --json
```

- `inventory` lists physical whole-disk members with their identity, stability, resolution, and fingerprint, then every observed BSD object with its backing physical disk.
- `resolve <bsd-name>` maps a whole disk, partition, synthesized container, or volume to its backing member and identity. Volume objects resolve to the physical whole disk that ultimately backs them (for an APFS volume, through the synthesized container and partition to the physical disk).

Exit codes: `0` success, `1` collection/runtime error, `2` usage error, `3` object not found or not backed by a physical whole disk.

The JSON schema identifier is `openraid.macos.identity.v1`. Keys are snake_case; `interface.protocol` is the transport protocol. The JSON output contains device serial numbers and should be treated as sensitive. Human-readable output is the default.

## Library

```swift
import OpenRAIDIdentity

let observations = try MacOSCollector.observe()
let inventory = Inventory.build(from: observations)
if let resolved = inventory.resolvedMember(forBSDName: "disk4s1"),
   resolved.member.isImportEligible,
   let fingerprint = resolved.member.fingerprint {
    // Propose resolved.member for import using the persistent fingerprint,
    // never the BSD name.
}
```

The pure layer (`Inventory.build`, `IdentityMapper`, `IdentityFingerprint`, normalization) operates on `DeviceObservation` values, so tests and fixtures exercise re-enumeration and bus changes without touching hardware. `MacOSCollector` is the thin live layer over IOKit and Disk Arbitration.

## Verified behavior

- `swift test --package-path macos/OpenRAIDIdentity` runs 21 tests: identity merge/normalization, golden and canonical fingerprint material, stability and conflict rules, object/volume mapping, re-enumeration/bus changes, JSON round-trip, and three live collector tests on the current Mac.
- On the dedicated M1 (macOS 27.3.1), the live tool reports one physical member (`disk0`, serial `0ba0180181900a2b`, 500,277,792,768 bytes, Apple Fabric internal solid-state) with stable identity and maps 20 BSD objects (including three synthesized APFS containers and their volumes/snapshots) back to it. `resolve disk0` returns the same fingerprint across runs.
- Fixtures cover external USB/SATA/PCIe-style devices, WWN-only devices, Disk Arbitration fallback fields, duplicate hardware IDs, and devices without a durable identifier.

## Limits

- Only the internal Apple Fabric disk of the dedicated M1 and current Mac has been exercised live. No external USB, Thunderbolt, SATA, or SAS enclosure has been attached to this package yet; those profiles are covered by fixtures until hardware is available.
- The internal Apple SSD does not publish a WWN; `wwn` is `null` on that device. WWN extraction is tested with fixture/DA device GUID values. Real-world WWN availability depends on what the device and its bridge expose.
- Synthesized whole media (for example APFS containers) are not members; they map to their backing physical whole disk. A volume on an APFS container resolves to that physical disk.
- The package targets macOS 13 or newer and is built with the Swift toolchain from Xcode. It is not yet consumed by a privileged helper, daemon, or the DriverKit extension (#43/#44); it is the identity layer those components will use.
- It is read-only and does not open `/dev/diskN`, mount volumes, or inspect filesystem contents.

## CI

`.github/workflows/ci.yml` runs `swift test --package-path macos/OpenRAIDIdentity` in the `macOS identity mapping` job on a GitHub-hosted `macos-latest` runner. This covers the identity package compile and live tests; the DriverKit system-extension spike still needs the dedicated Mac and is not run in CI.
