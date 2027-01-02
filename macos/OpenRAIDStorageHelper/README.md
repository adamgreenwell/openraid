# OpenRAID storage helper (Phase 0 scaffold)

`com.adamgreenwell.openraid.StorageHelper` is the v1 macOS storage-helper identity: a least-privilege client process that will own member-disk access, the portable OpenRAID core, and the DriverKit user-client connection to `com.adamgreenwell.openraid.VirtualDisk`.

This scaffold currently provides read-only IOKit discovery and status probing only. It matches the loaded `OpenRAIDVirtualDisk` dext service, prints the published status counters (`Tasks`, `Reads`, `Writes`, `ReadBytes`, `WriteBytes`, `ZeroReads`, `ZeroWrites`, `LastOpcode`), and reports whether a user client can be opened. The dext v0.1.8 now implements the read-only user client; `probe` will call selector 0 and print the returned status when the new dext is loaded. An ad-hoc signed helper carrying the `userclient-access` entitlement is used for development testing.

## Scope decisions

- v1 targets Apple Silicon M-series Macs only, macOS 27.3+.
- The helper is the user-client process; the host app `com.adamgreenwell.openraid` remains activation/status-only.
- [Bundle/OpenRAIDStorageHelper.entitlements](Bundle/OpenRAIDStorageHelper.entitlements) carries `com.apple.developer.driverkit.userclient-access` with the dext bundle ID as required; the helper bundle ID must be included in Apple's distribution entitlement/provisioning request.
- `Bundle/Info.plist` records the helper bundle identity and minimum macOS version; packaging as a signed helper/service bundle happens once the user client and distribution grant exist.

## Build and run

```bash
cd macos/OpenRAIDStorageHelper
swift build
.build/debug/openraid-storage-helper probe
```

The probe is read-only and does not mount volumes, write to devices, or require the user-client entitlement.

## Validated on the M1

On the dedicated M1 with v0.1.7 of the dext running, `openraid-storage-helper probe` found the `OpenRAIDVirtualDisk` service, printed its live counters (`Tasks`, `Reads`, `Writes`, `ReadBytes`, `WriteBytes`, `ZeroReads`, `ZeroWrites`, `LastOpcode`), and correctly reported the user client as unavailable because the dext does not implement one yet. This is read-only discovery only; the user client, entitlement-gated connection, and array I/O remain to be implemented.

## Planned v0.1.8 handshake

When the dext with the read-only user client is loaded, `probe` opens the user client with `IOServiceOpen` and calls selector 0 via `IOConnectCallStructMethod`. The returned status is expected to be version 1, 64 MiB capacity, 512-byte blocks, 131072 blocks, and the read-only flag. Until the user client is verified, the command remains a read-only probe.

## Tests

```bash
swift test --package-path macos/OpenRAIDStorageHelper
```

Covers the status structure layout against the C protocol, valid geometry, wrong version, wrong geometry, and missing read-only flag.
