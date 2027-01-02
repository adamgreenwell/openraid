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

On the dedicated M1 with v0.1.7 of the dext running, `openraid-storage-helper probe` found the `OpenRAIDVirtualDisk` service and printed its live counters. With v0.1.8 loaded, the ad-hoc entitlement-signed helper opened the user client and queried selector 0 successfully: `version=1 capacityBytes=67108864 blockSize=512 blockCount=131072 flags=0x1`, which validated as the read-only 64 MiB geometry. An unsigned copy of the same helper was denied (`IOServiceOpen` returned `0xe00002e2`), confirming the `userclient-access` entitlement is enforced. With v0.1.9 loaded on the M1, selector 1 reads 1-8 sectors by LBA and returns the deterministic RAM-disk pattern; `probe` opened the user client, validated the status, verified sector 0 against the expected bytes (`user-client read: sector 0 pattern valid (512 bytes)`), and confirmed that out-of-range/zero/oversized reads and an unknown selector are rejected; with v0.1.10 loaded it also validated the selector-2 target/LUN discovery result (`1 target(s), 1 LUN(s); target=0 lun=0 capacityBytes=67108864 blockSize=512 read-only`) (`user-client errors: invalid/out-of-range reads and unknown selector rejected`). This remains read-only status/discovery plus sector reads; array I/O, attach/detach/cancellation tests, and the production helper service are next.

## Planned v0.1.8 handshake

When the dext with the read-only user client is loaded, `probe` opens the user client with `IOServiceOpen` and calls selector 0 via `IOConnectCallStructMethod`. The returned status is expected to be version 1, 64 MiB capacity, 512-byte blocks, 131072 blocks, and the read-only flag. Until the user client is verified, the command remains a read-only probe.

## Attach/detach smoke test

With the helper built and ad-hoc entitlement-signed (see above), repeated open/status/read/close cycles can be exercised with:

```bash
sh scripts/attach-detach-smoke.sh .build/debug/openraid-storage-helper 5
```

On the M1 with v0.1.9 this passed 5/5 cycles: each cycle opened the user client, validated the status and sector-0 pattern, and closed the connection.

## Tests

```bash
swift test --package-path macos/OpenRAIDStorageHelper
```

Covers the status structure layout against the C protocol, valid geometry, wrong version, wrong geometry, and missing read-only flag.

## Cancellation scope

The current v0.1.10 user-client selectors are synchronous: status, target/LUN discovery, and sector read complete before `IOConnectCallMethod` returns, so there is no in-flight request to abort. Attach/detach and error-path behavior is covered by `probe` and `scripts/attach-detach-smoke.sh`. Cancellation and timeout tests will be added when asynchronous member/array I/O is introduced in the production helper.
