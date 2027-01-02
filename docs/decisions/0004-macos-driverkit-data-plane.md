# ADR 0004: macOS data plane through a DriverKit software SCSI controller

**Status:** Accepted (2027-01-02); Apple distribution entitlement grant remains pending

**Owners:** macOS driver maintainers

## Context

The architecture document currently proposes a storage kernel extension (kext)
using IOKit and IOStorageFamily for the macOS data plane, with a Phase 0 spike
to prove signing, approval, and a no-op virtual block device. It also says that
DriverKit must not be used to claim a block-device capability that the relevant
DriverKit families do not provide.

Two findings from the Phase 0 evaluation change that picture:

1. **A kext is not viable for the current developer account.** Distributing a
   kext requires notarization with a Developer ID Application certificate that
   has the kernel-extension capability (certificate extension
   `1.2.840.113635.100.6.1.18`). Apple's notarization guidance requires a
   kext-enabled Developer ID for kexts, and current Apple developer forum
   reports indicate kext signing is rarely granted and generally only to
   organization accounts. OpenRAID's current Apple Developer account is an
   individual account, and its standard Developer ID Application certificate
   does not have the kext capability. In addition, Apple Silicon requires
   Reduced Security and explicit user management of third-party kernel
   extensions; every user would have to lower their Mac's boot security.
2. **DriverKit now provides a software-controller block path.** DriverKit 27.3
   adds an explicit software-controller mode to `SCSIControllerDriverKit`
   (introduced in macOS 27.3). A dext declares it by setting
   `kIOPropertySoftwareIOKey` through `UserSetHBAProperties()` during
   `UserInitializeController()`. The system then performs no DMA mappings, and
   the dext reaches each I/O payload through `UserCopyDataBuffer()` (new in
   DriverKit 27.3). This is the supported way to build a virtual SCSI controller
   with no hardware provider.

`BlockStorageDeviceDriverKit` was also evaluated and is not suitable for a
software-backed virtual device. Its `DoAsyncReadWrite` hands the dext only a
raw `dmaAddr`; a virtual dext has no hardware to program, and DriverKit offers
no supported API to turn that address into memory the dext can read or write.
The software SCSI controller solves that problem by giving the dext an
`IOBufferMemoryDescriptor` through `UserCopyDataBuffer()`.

## Decision

- Pivot the macOS data plane evaluation from a kext to a **DriverKit software
  SCSI controller** using `SCSIControllerDriverKit`.
- Target **macOS 27.3 or newer** for this path. Older macOS releases are not
  covered by the software-controller API; supporting them would require a
  separate decision (such as a kext, which raises the signing and security
  issues above, or a different product shape).
- The macOS component remains an unprivileged host app that activates a DriverKit
  system extension. Users approve the extension in System Settings; no kext
  approval and no Reduced Security setting is required.
- Keep the portable OpenRAID core as the single storage engine. The macOS
  adapter's responsibility is to translate SCSI requests into core reads and
  writes over member disks and to return completions; it must not duplicate
  mapping, parity, or recovery logic.
- v1 macOS support targets **Apple Silicon M-series Macs only**, on macOS 27.3
  or newer. Intel Macs and pre-27.3 macOS are out of scope for v1.
- Use a separate least-privilege storage helper bundle,
  `com.adamgreenwell.openraid.StorageHelper`, as the user-client process. It
  owns member-disk access, the portable core, and the user-client connection;
  the host app remains activation/status-only.
- Request the following entitlements from Apple for distribution:
  - dext (`com.adamgreenwell.openraid.VirtualDisk`):
    `com.apple.developer.driverkit` and
    `com.apple.developer.driverkit.family.scsicontroller`;
  - host app (`com.adamgreenwell.openraid`):
    `com.apple.developer.system-extension.install` only;
  - storage helper (`com.adamgreenwell.openraid.StorageHelper`):
    `com.apple.developer.driverkit.userclient-access`, an array containing the
    dext bundle ID `com.adamgreenwell.openraid.VirtualDisk`. Include the helper
    bundle ID in the entitlement/provisioning request.
- Use a small RAM-backed LUN first (`spikes/macos-software-scsi/`) to prove
  launch, approval, LUN discovery, and read/write I/O before building the real
  adapter.

The decision is **Accepted** as of 2027-01-02: the Phase 0 spike now passes
APFS format and read/write verification. Apple's distribution entitlement grant
remains a release prerequisite; if it is not granted, this ADR will be revised
and the alternatives below reconsidered.

## Consequences

- **Minimum macOS version rises to 27.3** for the DriverKit path. v1 targets
  Apple Silicon M-series Macs only; Intel Macs and older macOS versions are out
  of scope for v1.
- **Apple must grant a DriverKit entitlement group** before distribution
  provisioning profiles can include the SCSI controller family. Development
  profiles may include the family entitlement while the request is pending.
- **User approval is required**, but the user does not have to reduce boot
  security or install a kernel extension.
- The macOS adapter is a virtual SCSI controller, not a block-storage driver:
  it must implement enough SCSI command behavior (target/LUN discovery,
  INQUIRY, READ CAPACITY, READ/WRITE, SYNCHRONIZE CACHE, error sense) for macOS
  and its filesystems to operate. That is more protocol surface than a raw
  block device, but it is the supported DriverKit path for software storage.
- The host app needs System Extension capability and, once a user client is
  added, the user-client entitlement scoped to the dext bundle ID.
- The app and dext must be Developer ID signed and notarized for distribution;
  App Store Connect Team API keys and `notarytool` are the chosen automation
  path.
- Booting from an OpenRAID volume remains out of scope.

## Alternatives considered

| Alternative | Why it is not chosen |
| --- | --- |
| Storage kext (IOKit/IOStorageFamily) | Requires kext-enabled Developer ID signing (not available to the individual developer account), notarization, and Apple Silicon Reduced Security for every user. |
| `BlockStorageDeviceDriverKit` | `DoAsyncReadWrite` provides only a DMA address; a software-backed virtual device cannot access the payload through a supported API. |
| FSKit or a file-provider filesystem with DiskImages | Publishes a filesystem, not a block device from the dext; adds an indirection layer and does not provide block-level parity. It remains a possible fallback product shape if the DriverKit route fails, but it is a scope change. |
| Drop macOS | Rejected unless no supported path exists; it would break the cross-platform promise. |

## Safety, security, and compatibility

- DriverKit keeps the driver in user space, reducing the impact of memory-safety
  defects compared with a kernel extension.
- The entitlement gate and Developer ID signing/notarization remain part of the
  trust chain; the host app requests activation through Apple's
  `SystemExtensions` framework and the user approves it.
- A software controller performs no DMA mappings and uses `UserCopyDataBuffer`
  for payloads; buffer ownership and release ordering follow the framework
  contract.
- The SCSI command parser must validate CDB lengths, LBA ranges, transfer
  lengths, and buffer sizes before touching storage, and must fail closed with
  CHECK CONDITION/sense data on invalid requests.
- The macOS adapter must serialize per-array state and never block device I/O
  while holding state locks; the request, cancellation, shutdown, and lock-order
  design record is [`specs/macos-driverkit-adapter.md`](../../specs/macos-driverkit-adapter.md).

## Review items

- Phase 0 spike result: compile, sign, approve, discover LUN, format, read/write
  verify, remove — v0.1.7 passes APFS format, 16 MiB write/remount SHA-256
  verification, and `diskutil verifyVolume` on the dedicated M1; removal requires
  interactive administrator authorization over SSH. See
  [`spikes/macos-software-scsi/`](../../spikes/macos-software-scsi/README.md) and
  commit `295b1d4`.
- Apple entitlement grant and distribution provisioning profile.
- Minimum supported macOS version (27.3) and Apple Silicon-only v1 scope — decided 2027-01-02.
- SCSI command coverage needed for Disk Utility, APFS, exFAT, and common tools.
- Follow-up scope updates for the existing macOS issues that name kexts
  (#14 and #40 are complete under the DriverKit scope; #47 remains).
- Security review of the macOS host app/dext boundary and IPC once the user
  client exists.
