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
- Build the dext for `x86_64` + `arm64e` on Apple Silicon and the host app for
  `arm64` + `x86_64`. Apple's DriverKit dexts are `arm64e`; an `arm64`-only
  build activated but did not launch. A release archive also needs a
  distribution-valid architecture set. The embedded dext target sets
  `SKIP_INSTALL: YES` so the archive contains only the app.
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
- LUN discovery works, but filesystem formatting and read/write are not yet
  validated. `diskutil eraseDisk APFS OpenRAIDTest disk4` writes the GPT and an
  `Apple_APFS` partition, then does not complete; APFS marks the volume
  `Damaged`. Diagnostics captured on v0.1.5 show normal 16 KiB WRITE(10) tasks
  succeeding, followed by repeated zero-length WRITE(10) tasks with `req=0`,
  `blocks=0`, `dir=1` at a small LBA (for example LBA 47, likely the APFS
  container superblock at the partition start). The request is genuinely
  zero-length at the framework boundary. Version 0.1.6 releases the copied data
  buffer before invoking `ParallelTaskCompletion` (the framework's documented
  ownership rule), logs READ/WRITE CDB-vs-requested-length mismatches, and
  publishes `ZeroReads`/`ZeroWrites` counters.
- Version 0.1.7 raises the reported HBA limits from one segment / 64 KiB to 256
  segments / 1 MiB per transfer (`kIOMaximumSegmentCount*`,
  `kIOMaximumSegmentByteCount*`, `kIOMaximumByteCount*`). The previous
  single-segment limit rejects page-straddling origin buffers on software
  controllers; a 256-segment / 1 MiB configuration is what lets software-
  controller APFS formatting proceed on macOS 27.3.1. Version 0.1.7 built and is
  installed on the M1. macOS `kernelmanagerd` stages replacements but leaves the
  old dext process alive in `[terminating for upgrade via delegate]`, and a
  follow-up activation/deactivation returned `OSSystemExtensionErrorDomain
  error 4`; a reboot is required to clear the old process and load the new build.
  Reboot and continue the APFS validation before relying on this spike for the
  macOS data-plane decision.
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
4. Run read/write tests against **only** that virtual disk. For example:

   ```bash
   diskutil list
   sudo diskutil eraseDisk APFS OpenRAIDTest diskN
   diskutil verifyVolume diskNs1
   ```

   Replace `diskN` with the virtual disk's identifier. Never select any other
   disk.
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
