# OpenRAID lab lanes and device safety

This document defines the test lanes and the rules for using them. It is a public procedure: **do not record hostnames, private network addresses, serial numbers, or other lab-identifying details in this repository.** The real device serials and lane inventories belong in an owner-only register, following the template in [`lab/device-register.md`](lab/device-register.md). The full lane requirements and storage topologies are in [`04-test-plan.md`](04-test-plan.md).

## Non-negotiable rules

1. **Primary system and data disks are never used for destructive tests.** This applies to physical machines and to VM host disks passed through by mistake.
2. Only expendable devices listed in the register and labelled **OPENRAID DESTRUCTIVE** may be written.
3. Every physical device has a unique external label and a private register entry matching its serial/WWN, capacity, lane, and location. Verify identity before every destructive session.
4. Virtual lanes use virtual disks only. Do not pass through host physical disks or personal data.
5. Snapshot the VM or record the physical host baseline before installing a test kernel, daemon, or driver.
6. The Linux hardware lane is heat-limited and runs only in supervised sessions; it is not an always-on soak or CI host.
7. Stop a session if a drive reports errors, approaches its temperature limit, or the enclosure is unsafe to touch.
8. Test data is synthetic and identifiable; keep outside checksums where a test could destroy or transform data.

## Lanes

| Lane | Environment | What it is for | Snapshot / reset requirement | Never |
| --- | --- | --- | --- | --- |
| **Linux on-demand hardware** | Ubuntu desktop with a PCIe SAS HBA/backplane in IT/HBA/JBOD mode and at least four expendable SAS drives | HBA passthrough, SMART/temperature, hot-plug, controller reset, physical power-loss and rebuild sessions once the simulation and VM gates pass | Record OS/kernel, HBA mode, drive labels/serials in the private register, and baseline state; power down and restore the documented baseline after the session | Leave it running unattended, use primary disks, or treat it as a permanent soak host |
| **macOS test machine** | Dedicated Apple Silicon Mac, image-backed virtual disks first; expendable physical volume only after read-only and write gates | System-extension load/approval, virtual media, read-only import, removal/replug stress, later mirror write tests | VM/disk-image snapshot or documented restore point before each risky build; uninstall path tested | Install on a machine holding irreplaceable data, pass through primary disks, or bypass OS approval |
| **Windows x64 physical** | Dedicated x64 Windows machine with expendable disks | Storport driver, real controller, power-loss and performance validation after the VM gates | Record Windows build, test-signing/Secure Boot state, controller, and disk inventory; create a restore point or image before driver installs | Use the primary system or data disks, load production-unsigned drivers, or skip the VM gate |
| **Linux ARM64 VM** | Ubuntu Desktop ARM64 guest on a dedicated VM host | ublk worker, filesystem, daemon-restart, CLI/API, and client iteration on virtual disks | Snapshot before kernel/daemon changes; revert to the clean snapshot after each experiment | Pass through host physical disks or expect it to cover physical HBA/SMART/power loss |
| **Windows x64 VM** | Dedicated x64 Windows 11 VM on a Hyper-V host | Test-signed Storport install, VHDX-backed arrays, Disk Management coexistence, Driver Verifier | Snapshot before driver installation; revert for each qualification run | Pass through host disks; treat a VM pass as hardware qualification |
| **Windows ARM64 VM** | Windows 11 ARM64 guest | User-mode app, service, CLI, installer, and UI smoke tests only | Snapshot and revert as above | Attempt to load the x64 kernel driver or claim driver coverage |

The Linux desktop, macOS Mac, and Windows physical machine are shared lab resources; schedule sessions and record who used which lane so a device is not simultaneously under two destructive tests.

## Network and credential isolation

- Use a network-isolated test machine or VM when software outside the project is executed for behavioral comparison.
- Keep test execution separate from development, signing, and release credentials.
- Store email/notification credentials in the OS credential vault, never in a test script or repository file.
- Do not copy private host inventories, serial numbers, or support bundles into public issues or pull requests; redact them first.

## Session outline

1. Confirm the lane, reservation, and disposable devices against the private register.
2. Ensure a current backup or snapshot exists; a snapshot is for restoring the test environment, not a backup of irreplaceable user data.
3. Record OS/kernel, controller mode, drive models/capacities (serials in the private register), and temperatures where applicable.
4. Apply the session test plan, with backups and external checksums for destructive steps.
5. Capture results and logs with secrets and serial numbers removed.
6. Shut down, revert the snapshot or restore the baseline, verify primary disks and host state are untouched, and clean temporary artifacts.
7. Update the private register and session record.

Use the [snapshot and cleanup checklist](lab/snapshot-cleanup-checklist.md) and the [device register template](lab/device-register.md).
