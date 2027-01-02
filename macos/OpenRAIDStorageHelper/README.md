# OpenRAID storage helper

`com.adamgreenwell.openraid.StorageHelper` is the v1 macOS storage-helper identity: a least-privilege client process that will own member-disk access, the portable OpenRAID core, and the DriverKit user-client connection to `com.adamgreenwell.openraid.VirtualDisk`.

This package currently provides read-only discovery/status probing, a supervised user-client service loop, and a packaged LaunchDaemon with install/remove scripts (helper v0.2.0). Member/array I/O and the local control API are still open under #98.

## What it does today

- `probe`: matches the loaded `OpenRAIDVirtualDisk` dext, prints its published counters (`Tasks`, `Reads`, `Writes`, `ReadBytes`, `WriteBytes`, `ZeroReads`, `ZeroWrites`, `LastOpcode`), opens the entitlement-gated user client, validates status (`version=1`, 64 MiB, 512-byte blocks, read-only), checks target/LUN discovery, reads sectors 0, 131071, and an 8-sector block at LBA 1234 against the deterministic pattern, and rejects invalid/out-of-range/unknown selectors. It also exercises the async selector pair:
  - `ReadSectorsAsync` (selector 3) normal completion with the 88-byte payload validated against the sector pattern;
  - `CancelRequest` (selector 4) cancellation, helper-side timeout then cancel;
  - busy rejection of a second in-flight request;
  - exactly-once callback delivery for every case.
- `serve`: discovers and opens the dext, validates the user client, keeps the connection under a one-second health poll, prints lifecycle lines, and reconnects with bounded exponential backoff (0.25s, 0.5s, 1s, 2s, 4s, 5s cap) when the dext is missing or a health check fails. SIGINT and SIGTERM trigger a clean close and exit 0. `serve --service-name <name>` overrides the dext service name for development/backoff testing.
- `version`: prints the helper version.
- Packaging: `scripts/package-helper.sh` builds a release bundle, signs it with the user-client entitlement, and runs `scripts/verify-package.sh`; `scripts/install-helper-service.sh` and `scripts/uninstall-helper-service.sh` manage the root-owned LaunchDaemon.

## Scope decisions

- v1 targets Apple Silicon M-series Macs only, macOS 27.3+.
- The helper is the user-client process; the host app `com.adamgreenwell.openraid` remains activation/status-only.
- [Bundle/OpenRAIDStorageHelper.entitlements](Bundle/OpenRAIDStorageHelper.entitlements) carries `com.apple.developer.driverkit.userclient-access` with the dext bundle ID as required; the helper bundle ID must be included in Apple's distribution entitlement/provisioning request.
- `Bundle/Info.plist` records the helper bundle identity and minimum macOS version. `Service/com.adamgreenwell.openraid.StorageHelper.plist` is the LaunchDaemon definition; distribution signing and notarization remain open under #81/#87.

## Build and run

```bash
cd macos/OpenRAIDStorageHelper
swift build
codesign --force --sign - --entitlements Bundle/OpenRAIDStorageHelper.entitlements .build/debug/openraid-storage-helper
.build/debug/openraid-storage-helper probe
.build/debug/openraid-storage-helper serve
```

The probe is read-only and does not mount volumes, write to devices, or require the user-client entitlement to build. On a development machine the ad-hoc entitlement signature is required to open the user client.

## Packaging and service installation

`scripts/package-helper.sh` builds a release helper, stages `OpenRAIDStorageHelper.app` with `Bundle/Info.plist`, copies the LaunchDaemon plist, signs the bundle with `Bundle/OpenRAIDStorageHelper.entitlements`, and runs `scripts/verify-package.sh`:

```bash
cd macos/OpenRAIDStorageHelper
sh scripts/package-helper.sh build/package
sh scripts/verify-package.sh build/package
```

By default packaging uses an ad-hoc signature (`SIGN_IDENTITY=-`) for the dedicated test Mac. For distribution, set `SIGN_IDENTITY="Developer ID Application: ..."`; that adds the hardened runtime and timestamp, but distribution still needs the granted entitlement profile and notarization (#81/#87).

Fixed install paths baked into the LaunchDaemon plist:

| Path | Contents |
| --- | --- |
| `/Library/Application Support/OpenRAID/OpenRAIDStorageHelper.app` | root:wheel helper bundle; executable `Contents/MacOS/openraid-storage-helper` |
| `/Library/LaunchDaemons/com.adamgreenwell.openraid.StorageHelper.plist` | root:wheel LaunchDaemon: `serve` as root, `RunAtLoad`, `KeepAlive` only on unsuccessful exit, `ThrottleInterval` 10s, logs under `/Library/Logs/OpenRAID/` |
| `/Library/Logs/OpenRAID/storage-helper.{out,err}.log` | launchd stdout/stderr logs |

Install or remove the service (administrator authorization required):

```bash
sudo sh scripts/install-helper-service.sh build/package
sudo sh scripts/uninstall-helper-service.sh
```

The installer verifies the packaged signature and that the plist executable path matches the install path, replaces the bundle and plist as root:wheel, bootstraps and kickstarts the LaunchDaemon, and checks the process is running. The uninstaller boots the service out, removes the plist and bundle, leaves logs in `/Library/Logs/OpenRAID`, and does not unload the dext (remove it with the host app's **Remove Driver** flow). Installing the helper service does not load or approve the dext.

The signed helper carries the restricted `com.apple.developer.driverkit.userclient-access` entitlement. On a Mac without development signing policy (SIP enabled, developer mode off), AMFI can kill that ad-hoc-signed binary at launch; `verify-package.sh` therefore inspects the signature statically instead of executing it.

## Service foundation

`Sources/OpenRAIDStorageHelperCore/ServiceSupport.swift` holds testable service bookkeeping:

- `ReconnectPolicy` — bounded exponential backoff (initial 0.25s, factor 2, 5s cap).
- `AsyncRequestTable` — bounded in-flight read table (default 32 outstanding) with monotonic request IDs, LBA/block validation, and the completion-once rule: the first completion, cancellation, or timeout removes the record and later replies for that ID are discarded. It is the helper-side bookkeeping for the production request flow; the dext request path is not wired to it yet.

## Validated on the M1

With dext v0.1.13 and helper v0.2.0:

- `probe` passed all synchronous checks (status, target/LUN discovery, sector reads, error rejections) and all five async checks across 3 consecutive runs; the dext PID stayed stable and no new crash reports were produced. An unsigned copy of the helper is denied (`IOServiceOpen` returned `0xe00002e2`), confirming the `userclient-access` entitlement is enforced.
- `serve` connected, validated `version=1 capacityBytes=67108864 blockSize=512`, polled health, and exited 0 cleanly on SIGTERM (`checks=3`) and SIGINT (`checks=2`). A missing-service run logged retries at 0.25s, 0.50s, and 1.00s and exited 0 on SIGTERM.
- `sh scripts/attach-detach-smoke.sh .build/debug/openraid-storage-helper 5` passed 5/5 open/validate/close cycles with the dext PID stable.
- Packaging: `sh scripts/package-helper.sh build/package` passed on the M1 (ad-hoc signed `OpenRAIDStorageHelper.app`, identifier `com.adamgreenwell.openraid.StorageHelper`, version 0.2.0, LaunchDaemon plist linted); the packaged binary ran `version` (0.2.0) and the full `probe` (all synchronous and async checks) with the dext PID stable.
- LaunchDaemon install/uninstall (administrator): `sudo sh scripts/install-helper-service.sh build/package` passed (`install_rc=0`); `launchctl print system/com.adamgreenwell.openraid.StorageHelper` showed `state = running` with the expected program and `serve` argument; the stdout log showed `serve: connected: version=1 capacityBytes=67108864 blockSize=512 readOnly=true`; stderr was empty; the process ran from `/Library/Application Support/OpenRAID/OpenRAIDStorageHelper.app/Contents/MacOS/openraid-storage-helper serve`. `sudo sh scripts/uninstall-helper-service.sh` passed (`uninstall_rc=0`); afterwards `launchctl print` could not find the service, the bundle directory was gone, and no helper process remained. The logs stayed under `/Library/Logs/OpenRAID`, and the dext PID stayed stable.

Earlier dext revisions validated the same synchronous probe path from v0.1.8 through v0.1.10 and the async selector pair at v0.1.12; see the main [macOS runbook](../../docs/macos-runbook.md) for the full history.

## Attach/detach smoke test

With the helper built and ad-hoc entitlement-signed (see above):

```bash
sh scripts/attach-detach-smoke.sh .build/debug/openraid-storage-helper 5
```

## Tests

```bash
swift test --package-path macos/OpenRAIDStorageHelper
```

Covers the status and target/LUN structure layouts against the C protocol, geometry validation, sector pattern, read bounds, async completion word layout (5 header words + 11 payload words = 16 words / 88 bytes), reconnect backoff, and the bounded request table (admission, capacity, monotonic IDs, completion-once, cancellation/timeout, late-reply discard).

## Open work

Tracked in #98: dext request path and member/array read I/O in the helper service, local status/control API, and stress tests for disconnect/deactivation with outstanding requests. Distribution signing and notarization are tracked under #81/#87.
