# macOS software SCSI controller spike (Phase 0)

This directory is an evaluation vehicle for a macOS virtual block device that
does **not** use a kernel extension. It is not part of the OpenRAID workspace
and is not a storage driver.

## Why this spike exists

OpenRAID's macOS data plane needs to present an array as a block device. A
kernel extension would require kext-enabled Developer ID signing, which is not
available to an individual Apple Developer account, and would require users to
reduce boot security on Apple Silicon.

DriverKit is the user-space alternative. During the initial evaluation:

- `BlockStorageDeviceDriverKit` was found to be unsuitable for a software-backed
  virtual device: `DoAsyncReadWrite` hands the dext only a DMA address, and
  DriverKit does not provide a supported way for a virtual dext to map that
  address into memory it can read or write.
- DriverKit 27.3 adds an explicit **software controller** mode to
  `SCSIControllerDriverKit`. A dext sets `kIOPropertySoftwareIOKey` through
  `UserSetHBAProperties()` during `UserInitializeController()`, performs no DMA
  mappings, and accesses each I/O payload through `UserCopyDataBuffer()`.

This spike builds a software SCSI controller with one 64 MiB RAM-backed LUN to
verify that path end to end: extension activation, LUN discovery, and SCSI
read/write I/O.

## What it does

- `OpenRAIDHost` is a minimal SwiftUI app that requests activation of the
  embedded DriverKit extension through the `SystemExtensions` framework.
- `OpenRAIDVirtualDisk` subclasses `IOUserSCSIParallelInterfaceController` with
  no hardware provider. It creates target 0 and reports LUN 0, backed by a
  64 MiB buffer allocated in the dext.
- The dext answers the SCSI commands needed to discover a disk and read/write
  it: INQUIRY, TEST UNIT READY, REQUEST SENSE, READ CAPACITY(10), READ
  CAPACITY(16), MODE SENSE(6/10), REPORT LUNS, READ(10/16), WRITE(10/16), and
  SYNCHRONIZE CACHE(10/16). Other opcodes return CHECK CONDITION with an
  ILLEGAL REQUEST sense key.
- The RAM disk is not persistent and has no relationship to OpenRAID member
  disks, parity, or recovery. Use it only as disposable test media.

## Requirements

- macOS 27.3 or newer on Apple Silicon (the software-controller APIs were
  introduced in DriverKit 27.3).
- v1 targets Apple Silicon M-series Macs only (macOS 27.3+). Build the dext for
  `arm64e` and the host app for `arm64`; no x86_64 slices are produced. Apple's
  DriverKit dexts are `arm64e`; an `arm64`-only dext activated but did not
  launch. The embedded dext target sets `SKIP_INSTALL: YES` so the archive
  contains only the app.
- Xcode 27.3 with the DriverKit 27.3 SDK.
- `xcodegen` to generate the Xcode project.
- An Apple Developer team with these entitlements attached to its profile:
  - DriverKit extension: `com.apple.developer.driverkit` and
    `com.apple.developer.driverkit.family.scsicontroller`
  - Host app: `com.apple.developer.system-extension.install`
    (`com.apple.developer.driverkit.userclient-access` is needed only once the
    host app talks to the dext through a user client, which this spike does not
    do yet).

The DriverKit development provisioning profile includes the SCSI controller
family entitlement; a Developer ID distribution profile for the entitlement is
still pending. Local development uses developer mode enabled and SIP disabled
on a dedicated test Mac; see Apple's "Debugging and testing system extensions"
documentation. Never do that on a primary machine.

## Current status (2027-01-01)

- The host app and dext build and sign with Apple Development. The automatic
  DriverKit Team Provisioning Profile contains the M1's provisioning UDID and
  `com.apple.developer.driverkit.family.scsicontroller`; clearing a stale cached
  profile and rebuilding with `-allowProvisioningUpdates
  -allowProvisioningDeviceRegistration` regenerated it with the device. On the
  dedicated M1 (macOS 27.3.1) with SIP disabled and developer mode enabled, the
  extension activates to `[activated enabled]`, `kernelmanagerd` spawns the
  dext, and the dext creates `/dev/disk4` as a 64 MiB fixed SCSI disk with
  512-byte logical blocks (product `Virtual Disk`).
- LUN discovery works, and v0.1.7 now passes end-to-end filesystem I/O on the
  dedicated M1: `diskutil eraseDisk APFS OpenRAIDTest disk4` partitions and
  mounts the 64 MiB RAM disk; a 16 MiB random write survives unmount and
  `diskutil mountDisk disk4` with a matching SHA-256, and `diskutil verifyVolume`
  exits 0. Dext counters after the validation run: Tasks=823, Reads=481,
  Writes=254, ZeroReads=0, ZeroWrites=0; no ZEROWRITE or MISMATCH diagnostics
  were emitted. The validation script was run again from a clean state and
  returned `RESULT: PASS` with Tasks=1571, Reads=846, Writes=555, ZeroReads=0,
  ZeroWrites=0.
- The earlier v0.1.5 failure was traced to the reported HBA limits: normal
  16 KiB WRITE(10) tasks succeeded, then the framework sent genuinely
  zero-length WRITE(10) tasks (`req=0`, `blocks=0`) at a small LBA (for example
  47, likely the APFS container superblock at the partition start). Version
  0.1.6 released the copied data buffer before invoking `ParallelTaskCompletion`
  (the framework's documented ownership rule), logged CDB-vs-requested-length
  mismatches, and published `ZeroReads`/`ZeroWrites` counters. Version 0.1.7
  raised the reported limits from one segment / 64 KiB to 256 segments / 1 MiB
  per transfer (`kIOMaximumSegmentCount*`, `kIOMaximumSegmentByteCount*`,
  `kIOMaximumByteCount*`), which removed the malformed zero-length writes.
- v0.1.8 adds a read-only `OpenRAIDUserClient` (`IOUserClient`) exposed through
  `NewUserClient` and the `UserClientProperties` personality dictionary. Selector
  0 returns an `OpenRAIDUserClientStatus` structure (protocol version, 64 MiB
  capacity, 512-byte block size, block count, read-only flag) through
  `IOConnectCallStructMethod`; no mutating or member-I/O selector exists yet.
  The build was signed, staged as `[activated enabled]`, and loaded on the M1;
  an ad-hoc signed helper carrying the `userclient-access` entitlement opened
  the user client and received `version=1 capacityBytes=67108864 blockSize=512
  blockCount=131072 flags=0x1`, matching the read-only 64 MiB geometry. An
  unsigned copy of the helper was denied with IOServiceOpen error
  `0xe00002e2`, confirming the entitlement gate. v0.1.9 adds read-only selector
  1 (`ReadSector`): scalar input `[lba, blocks]` (1-8 blocks) returns the
  deterministic RAM-disk pattern through `IOConnectCallMethod`. With v0.1.9
  loaded, the entitlement-signed helper opened the user client, validated the
  status, and read sector 0 with a matching 512-byte pattern. v0.1.10 adds
  selector 2 (`GetTargetConfig`), returning target 0 / LUN 0, one target and
  one LUN, 64 MiB capacity, 512-byte block size, and the read-only flag; the
  helper validates that discovery result. With v0.1.10 loaded, the helper
  reported `1 target(s), 1 LUN(s); target=0 lun=0 capacityBytes=67108864
  blockSize=512 read-only` alongside the validated status and sector reads.
  Write selectors remain absent.
- Extension removal through `OSSystemExtensionRequest.deactivationRequest`
  returns `OSSystemExtensionErrorDomain error 13` (authorization required) when
  driven over SSH without interactive administrator authorization; the GUI
  **Remove Driver** path remains available for a supervised removal.
- Developer ID archive export reaches provisioning and fails with "Team ...
  does not have permission to create Developer ID provisioning profiles".
  Developer ID distribution needs provisioning profiles for both bundle IDs
  (and the granted entitlement group) in the developer portal.
- `IOResourceMatch` was removed from the dext personality during matching
  experiments; the kernel still matches the dext, so we follow Apple's working
  `IOUserResources` personality shape.

## Build

```bash
cd spikes/macos-software-scsi
xcodegen generate

# Compile-only check (no signing):
xcodebuild -project OpenRAIDVirtualDiskSpike.xcodeproj \
  -scheme OpenRAIDHost -configuration Debug -derivedDataPath build \
  CODE_SIGNING_ALLOWED=NO build

# Signed build for a Mac that can run system extensions:
DEVELOPMENT_TEAM=<your-team-id> xcodebuild \
  -project OpenRAIDVirtualDiskSpike.xcodeproj \
  -scheme OpenRAIDHost -configuration Debug -derivedDataPath build build
```

The app is written to
`build/Build/Products/Debug/OpenRAIDHost.app`; the DriverKit extension is
embedded at `Contents/Library/SystemExtensions/com.adamgreenwell.openraid.VirtualDisk.dext`.

## Run and test

1. Copy `OpenRAIDHost.app` to `/Applications` and launch it. The spike requests
   extension activation automatically at launch (the **Install Driver** button
   is also available); its current status is also written to
   `/tmp/openraid-host-status.txt` for remote diagnosis.
2. Approve the extension in **System Settings → General → Login Items &
   Extensions → Extensions → Driver Extensions** (click the info button next to
   Driver Extensions if the list is collapsed; macOS may show a related
   security prompt). Do not look under Privacy & Security; the pane lives under
   General.
   `systemextensionsctl list` should then show the extension as active instead
   of `[activated waiting for user]`.
3. Confirm the extension is active with `systemextensionsctl list` and by
   checking that a 64 MiB disk appears in `diskutil list` (the INQUIRY response
   reports `OPENRAID` as the manufacturer and `Virtual Disk` as the product).
4. Run the reproducible APFS validation script against **only** that virtual disk:

   ```bash
   scripts/validate-disk.sh disk4 OpenRAIDTest
   ```

   The script refuses to touch anything that is not the 64 MiB SCSI `Virtual Disk`,
   then formats APFS, writes 16 MiB of random data, unmounts/remounts, compares
   SHA-256, and runs `diskutil verifyVolume`. Never pass another disk identifier.
5. Inspect the dext's counters with `ioreg -r -n OpenRAIDVirtualDisk -l` (keys
   `Tasks`, `Reads`, `Writes`, `ReadBytes`, `WriteBytes`, `LastOpcode`) and its
   log messages with `log stream --predicate 'eventMessage CONTAINS "OpenRAIDVirtualDisk"'`.
6. Remove the extension with **Remove Driver** in the host app.

## What to record for the Phase 0 decision

- Build result on macOS 27.3 with Xcode 27.3 (compile-only check is sufficient
  before the entitlement is granted).
- Signed extension's entitlements and provisioning profile details.
- Activation result, any user-approval step, and any reboot requirement.
- Whether the LUN appears in `diskutil list` and in Disk Utility.
- Whether host read/write and `diskutil eraseDisk` / `verifyVolume` succeed,
  with the dext counters as evidence.
- Any SCSI command that fails or is missing for normal disk use.
- Performance and stability notes only after basic I/O works.

The outcome determines whether macOS v1 stays block-level through a DriverKit
software SCSI controller, or whether the macOS scope needs to change.
