# OpenRAID test plan

This plan describes how OpenRAID storage behavior is validated before and after code reaches a real block device.

## Test principles

1. Simulation comes before physical writes.
2. Every storage path has a deterministic model or independent oracle.
3. VMs validate integration and user-space behavior, not controller or power-loss guarantees.
4. Physical tests use only expendable, labelled disks.
5. A test pass is evidence for a specific geometry, OS, kernel, firmware, and hardware combination — not a universal claim.

## Test layers

| Layer | Coverage |
| --- | --- |
| Unit | Parity arithmetic, checksums, metadata encoding, stripe mapping, state transitions, plan validation |
| Property/model | Random geometries, arbitrary single/double member loss, mapping against an independent oracle, metadata round-trips |
| Fuzz | ODF parser, control API, CLI parser, malformed plan documents |
| Deterministic simulation | Read/write/flush interleavings, torn metadata, interrupted rebuild/scrub, stale member rejoin |
| VM integration | Real OS block stack, filesystems, daemon-kill/restart, udev/udisks2 and Disk Management coexistence |
| Hardware | SAS/SATA/NVMe transports, SMART, hot-plug, controller resets, real power loss, rebuild at scale |
| Performance | Sequential/random I/O, degraded reads, partial-stripe writes, rebuild interference and throttling |

## Supported topologies

At least four drives are required for the minimum geometry of every planned RAID level. Five or six drives enable larger arrays and hot-spare cases.

| Level | Minimum drives | Four-drive example | Five/six-drive additions |
| --- | ---: | --- | --- |
| Non-RAID | 1 | One managed member | Remaining drives can be used for other volumes |
| RAID 0 | 2 | Four data stripes | Wider stripes with five or six members |
| RAID 1 | 2 | Two-way or four-way mirror | Larger mirrors or spare disks |
| RAID 10 | 4 (even) | Two mirror pairs | Six drives: three pairs |
| RAID 4 | 3 | Three data + one dedicated parity | More data members with one parity |
| RAID 5 | 3 | Three data + one distributed parity | Five drives: four data + one parity, plus possible hot spare; six: five + one |
| RAID 6 | 4 | Two data + two distributed parity | Five: three data + two parity; six: four data + two parity |
| RAID 6+ | 4 | Two data + two dedicated parity | Six: four data + two dedicated parity |

A single four-bay enclosure cannot test a four-member array plus a dedicated hot spare. Use a fifth drive or a smaller active member count for that test.

## Lab lane requirements

- **Linux on-demand hardware lane:** Ubuntu desktop with a PCIe SAS HBA/backplane in IT/HBA/JBOD mode and at least four expendable SAS drives. Kernel 6.0 or newer with `ublk_drv`. This lane is heat-limited and runs only for supervised sessions.
- **macOS lane:** dedicated Apple Silicon Mac with image-backed virtual disks for early storage-adapter and crash tests. The Phase 0 evaluation is assessing a DriverKit software SCSI controller under [ADR 0004](decisions/0004-macos-driverkit-data-plane.md); a disposable physical test volume is used only after the read-only and write-path gates.
- **Linux virtual lane:** an Ubuntu Desktop ARM64 VM for fast ublk, filesystem, CLI/API, and desktop-client iteration on virtual disks. It does not test physical HBA, SMART, controller, or power-loss behavior.
- **Windows x64 virtual lane:** a dedicated x64 Windows 11 VM on a Hyper-V host for test-signed Storport driver installation, VHDX-backed arrays, Disk Management coexistence, and Driver Verifier.
- **Windows x64 physical lane:** a physical x64 Windows machine for real controller, driver, and power-loss validation after the VM gates. Use expendable disks only; record OS build, test-signing/Secure Boot state, controller, and disk inventory before the session.
- **Windows ARM64 virtual lane:** user-mode application, service, CLI, installer, and UI smoke tests only. It cannot load the x64 kernel driver.
- **Additional SAS bay:** must expose each disk individually. A hardware-RAID enclosure presenting one aggregate disk is not a valid member-test lane.

Snapshots are taken before installing a test kernel, daemon, or driver. VMs use virtual disks only and never pass through host physical disks or personal data.

## Supervised hardware session procedure

Heat-limited hardware runs on demand, not as an unattended nightly runner.

1. Schedule a session while the machine can be powered and later shut down.
2. Record OS/kernel, HBA firmware/mode, drive model/serial/WWN, and `lsblk` output.
3. Record idle drive and enclosure temperatures and room ambient.
4. Run the session's grouped tests. Stop if a drive approaches the manufacturer's limit, reports errors, or the enclosure is unsafe to touch.
5. Capture logs and results, then shut the machine down.
6. For longer soak coverage, use an always-on host or image-backed/VM environments until cooling is adequate.

Thermal observations are test results. Do not infer sustained performance from a short cool-start run.

## Functional and failure scenarios

### Linux adapter

- Expose a volume as an ordinary block device; format and mount with ext4, XFS, and Btrfs.
- Create, import, export, delete, verify, scrub, and rebuild.
- Kill and restart the daemon under read and write load. Verify that outstanding I/O fails rather than being silently duplicated, then confirm explicit recovery and state validation.
- Exercise flush/FUA persistence, `scsi_debug` or device-mapper error injection, and udev/udisks2 automount prevention.
- Refuse disks containing foreign mdadm, LVM, ZFS, or Btrfs signatures.

### RAID and recovery

- Remove one member from RAID 0 (unrecoverable), RAID 1, RAID 4/5, and RAID 6/6+.
- Remove one member from each mirror pair in RAID 10; then remove both members of one pair and verify the array reports data loss.
- Remove two members from RAID 6 and 6+ and reconstruct.
- Reinsert a stale member and verify generation/bitmap handling.
- Interrupt rebuild and scrub with pause, resume, cancel, reboot, and member failure.
- Verify that scrub reports ambiguity and never silently chooses an incorrect copy.

### Cross-platform ODF handoff

Create and populate an array on one OS, export it, import it read-only on each other supported OS, and verify member identity, metadata, and raw data with independent checksums. Filesystem mounting is tested only where the host has a compatible filesystem driver.

## Data-safety gates

Before a write-capable release:

- acknowledged writes survive the documented crash model;
- recovery never silently selects an older metadata generation;
- a stale plan or replaced device is refused;
- destructive operations fail closed on unknown signatures or ambiguous member sets;
- a verified backup is required before tests that can destroy a test array;
- test artifacts use identifiable patterns and external checksums;
- refusal paths are tested as carefully as success paths.

## Release qualification

A release requires:

- complete simulation/fault-injection results across all supported RAID levels;
- Linux ublk tests on the supported kernel floor and a patched kernel within the matrix;
- macOS kext load/unload and read/write tests on the supported OS floor;
- x64 Windows Storport tests with Driver Verifier on the supported Windows versions, including at least one physical x64 machine;
- clean install, upgrade, rollback, and uninstall on clean VMs for every target OS;
- long-duration soak on an always-on machine or documented equivalent, with thermal data where hardware is involved;
- published limitations for hardware, filesystems, and boot support.
