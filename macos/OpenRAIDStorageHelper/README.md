# OpenRAID storage helper (Phase 0 scaffold)

`com.adamgreenwell.openraid.StorageHelper` is the v1 macOS storage-helper identity: a least-privilege client process that will own member-disk access, the portable OpenRAID core, and the DriverKit user-client connection to `com.adamgreenwell.openraid.VirtualDisk`.

This scaffold currently provides read-only IOKit discovery and status probing only. It matches the loaded `OpenRAIDVirtualDisk` dext service, prints the published status counters (`Tasks`, `Reads`, `Writes`, `ReadBytes`, `WriteBytes`, `ZeroReads`, `ZeroWrites`, `LastOpcode`), and reports whether a user client can be opened. The dext does not yet implement a user client, so the open step is expected to report `unavailable` until that lands.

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
