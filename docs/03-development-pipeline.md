# OpenRAID development pipeline

**Status:** proposed execution plan, not a schedule commitment.

> **Platform note:** The macOS data-plane text in this plan reflects the original kernel-extension proposal. [ADR 0004](decisions/0004-macos-driverkit-data-plane.md) (Proposed) records the evaluation of a DriverKit software SCSI controller on macOS 27.3+ after finding that kext distribution is not available to the current individual developer account and that Apple Silicon kexts require Reduced Security. Update the phase details when that ADR is accepted.

This plan is deliberately front-loaded with specification, simulation, and platform feasibility. The expensive failures in storage software happen when a kernel driver is built before the format, recovery rules, and test oracle are trustworthy.

## Operating principles

1. **Correctness before features.** A slower array is annoying; a silently corrupt array is unacceptable.
2. **One implementation of the storage logic.** Simulation and drivers exercise the same core code.
3. **No real-disk writes before simulation and VM gates pass.**
4. **Every destructive action is planned, reviewed, and applied with identity checks.**
5. **Private notes and third-party artifacts are not build inputs.** CI rejects unlicensed binaries, private data, and content the project does not have rights to distribute.
6. **Signing and installation are designed early.** A driver that cannot be shipped is a prototype, not a deliverable.
7. **Cross-platform behavior is specified once and qualified per OS.** Do not hide platform gaps behind a common label.

## End-to-end flow

```mermaid
flowchart LR
    R["Requirements<br/>use cases + constraints"] --> S["Specification<br/>ODF, RAID semantics, API"]
    S --> C["Portable core<br/>mapping, parity, state machines"]
    C --> SIM["Simulator + oracle<br/>fault + crash testing"]
    SIM --> LNX["Linux ublk lane<br/>userspace block device"]
    LNX --> P["Parity + rebuild hardening<br/>RAID 4/5/6/6+"]
    SIM --> MR["macOS read-only adapter"]
    MR --> MW["macOS write MVP<br/>RAID 0/1/10"]
    MW --> P
    S --> W["Windows Storport adapter"]
    MW --> W
    C --> CTL["Daemon + API + CLI"]
    CTL --> UI["Native GUIs"]
    P --> INT["Integration + hardware qualification"]
    W --> INT
    UI --> INT
    INT --> REL["Signed beta → GA"]
```

The Linux lane can start as soon as the core interface is stable because ublk keeps the data plane in user space. It is the earliest path to real SAS hardware. The Windows adapter can start after ODF mapping and the core interface are stable, rather than waiting for every macOS feature. The control plane and clients can be developed in parallel against the simulator.

## Phase plan and gates

Estimates are rough order-of-magnitude ranges in **person-weeks**, assuming experienced systems/storage engineers. They include implementation, review, and tests, but not long procurement or external approval delays.

| Phase | Goal | Main deliverables | Exit gate | Rough effort |
| --- | --- | --- | --- | --- |
| **0. Frame and de-risk** | Decide whether the project can be built and shipped cleanly | License and contribution policy; name decision; ODF invariants; Linux ublk, macOS kext, and Windows Storport no-op feasibility spikes; dedicated lab definition; CI skeleton | A no-op virtual block device demonstrated on all three target platforms; Linux kernel/HBA availability confirmed; legal go/no-go; no third-party binaries or private data in build; one page of unresolved platform blockers | 6-10 |
| **1. Specification and pure core** | Make the RAID logic provable without a kernel | ODF v1 draft spec; RAID geometry rules; independent oracle; Rust `format`, `mapping`, `parity`, `state`; simulator; crash/fault harness; conformance vectors | All supported levels pass randomized single/double loss and malformed-input testing; recovery state machine review complete; format spec ready for driver consumers | 14-22 |
| **2. Linux ublk integration** | Turn the proven core into a real block device on the Ubuntu lane | `openraid-ublk` worker; read-only discovery/import; non-RAID/0/1/10 writes; ublk recovery flags; systemd/udev/udisks integration; Unix-socket control path; first SAS hardware runs | Ubuntu sees OpenRAID volumes as ordinary disks; ext4/XFS/Btrfs I/O and crash tests pass; daemon kill/restart does not duplicate writes; the confirmed SAS drive set is exercised only after HBA/JBOD and backup checks | 8-14 |
| **3. macOS read-only adapter** | Prove the macOS platform data path safely | Kext skeleton on test Mac; IOKit virtual media for existing simulated array images; read-only import/discovery; daemon-to-driver user client; read-only CLI using the API | Read-only mount of each core-supported level works through real OS storage stack; no kernel panics under discovery/removal/error tests; uninstall/reinstall path documented | 8-12 |
| **4. macOS writable MVP** | First useful, real arrays on macOS | Writes for non-RAID/0/1/10; create/import/export/delete; dense logging; error handling; initial crash-consistency tests; Disk Utility coexistence | Crash suite passes for write-through policy; two-drive mirror survives one member removal and re-add; plan/apply safety refuses stale or wrong devices; limited beta on lab hardware | 8-14 |
| **5. Parity and rebuild** | Reach the full planned storage feature set on Linux and macOS | RAID 4/5/6/6+ data path; journal/write-intent mechanism; scrub/verify; rebuild pause/resume/throttle; SMART and health events; volume safeguards | Double-member loss recovery on RAID 6/6+; write-hole and torn-write tests pass; rebuild survives reboot; degraded policy verified; performance baseline documented on Linux and macOS | 14-22 |
| **6. Windows data plane** | Portable array behavior on Windows | Storport miniport; device enumeration; SCSI command handling; service glue; shared-core integration; Windows test harness | Windows sees healthy arrays as disks; NTFS/ReFS/exFAT format and I/O pass; single/double member loss tests pass in an x64 VM and on the physical x64 Windows test machine; driver verifier clean | 14-24 |
| **7. Control plane, clients, packaging** | Make it usable by normal humans on all three systems | Versioned API; `openraidctl`; Linux CLI and desktop client (scope/toolkit TBD); macOS SwiftUI app; Windows .NET app; `openraidd` systemd service, udev rules, Linux packages; macOS and Windows installers; notifications; diagnostics; docs | Clean install/upgrade/uninstall on Linux, macOS, and Windows; non-admin monitoring works; destructive plans require review; UI has no copied assets or text; signed packages produced | 16-26 |
| **8. Hardening and launch** | Release a conservative 1.0 | Threat model; fuzzing and static analysis; performance tuning; long soak on all three OS families; Linux kernel/ublk matrix; fault-injection matrix; recovery runbooks; beta feedback; SBOM; signed release process | Release gates below all pass; no open critical data-loss findings; legal/name review complete; supported hardware/OS matrix published with limitations | 14-24 |

**Total planning range:** roughly 100-170 person-weeks, or 23-39 person-months, before accounting for external approval latency. Two experienced engineers working in parallel could target roughly 12-20 elapsed months for a carefully scoped 1.0; a solo developer should expect roughly 23-39 months. These are planning ranges, not promises.

### Why this order

- **Pure core before driver:** every parity and recovery bug is cheaper to find in deterministic simulation. A kernel panic is not a test report.
- **Linux before macOS as the physical lane:** ublk gives the same core a real block device without a custom kernel module, so the Ubuntu desktop can validate real I/O, crash behavior, and hot-plug sooner. macOS kext signing still starts in Phase 0 because it has the longest approval lead time.
- **Read-only before write:** it validates discovery, identity, media creation, and error paths without risking data.
- **Mirrors before parity:** RAID 0/1/10 exercise the block-device stack without the RAID 5/6 write-hole problem. They build confidence in the adapter while the write-intent design is reviewed.
- **All three platform spikes in Phase 0:** kext approval, Windows attestation, or a missing/unsuitable ublk implementation can invalidate a platform plan. Learn that before building the product around an assumed capability.
- **UI after the API:** the UI should be a client, not the owner of storage policy.

## Phase details and concrete outputs

### Phase 0: feasibility before commitment

Naming and policy:

- decide whether to use the name **OpenRAID** or pick a cleared alternative;
- choose the project license and contribution policy;
- define a review process for new dependencies, specifications, and contributor sign-off.

Platform spikes:

- **Linux:** use the Ubuntu Desktop VM for fast iteration on a minimal ublk server that exposes a RAM-backed read-only block device: format/mount it, kill and restart the server under the recovery flags, and record the behavior. Also check the VM kernel's `ublk_drv` availability. On the dedicated Ubuntu desktop, record the kernel release, confirm `ublk_drv`, and check that the PCIe SAS controller exposes every connected disk individually in IT/HBA/JBOD mode, whether there are five or six drives, and whether SMART/temperature data is visible. The desktop is the lowest-risk route to real hardware but is powered only for supervised sessions because it is heat-limited.
- **macOS:** acquire/confirm the appropriate Developer ID, KDK, and notarization path. Build a no-op kext that publishes a virtual block device. Install it on the dedicated test Mac via the normal user-approval flow. Record the exact required security posture and uninstall procedure. Do not test on a machine with irreplaceable data.
- **Windows:** build a minimal Storport virtual miniport exposing a read-only RAM disk. Sign it for the lab and load it in a dedicated x64 Windows test VM, then validate the same build on the physical x64 Windows test machine. Document the production signing route (attestation/WHQL as applicable) and x64-only scope.
- Confirm that the proposed freestanding core can be linked into the macOS and Windows kernel toolchains, or record why a C/C++ adapter implementation is required. Linux uses the ordinary user-space build.

Project setup:

- create CI with formatting, linting, unit tests, and license/dependency scanning;
- create a `specs/` process and templates for format and behavior decisions;
- define a CI content-hygiene check that rejects third-party binaries, private data, and unlicensed dependencies;
- establish a vulnerability/security-reporting channel before public launch.

### Phase 1: specification and pure core

Deliver:

- ODF v1 draft with field-level layout and a conformance test suite;
- RAID mapping specification for non-RAID, 0, 1, 4, 5, 6, 6+, and 10;
- independent reference implementation (for tests only) in a different language, or a mathematically independent oracle;
- portable core with no OS calls;
- deterministic simulator with member add/remove, read/write errors, short writes, timeouts, torn metadata, reboot, and stale-member rejoin;
- property tests for geometry calculation, mapping, parity, reconstruction, and generation selection;
- fuzz targets for every metadata parser and API decoder;
- a crash-consistency model for the chosen write policy.

The Phase 1 gate is not "all happy-path tests pass." It is "the model survives adversarial member loss and torn writes without silently guessing."

### Phase 2: Linux ublk integration

Deliver:

- an `openraid-ublk` worker built from the shared core, exposing one `/dev/ublkbN` per volume, supervised by `openraidd`;
- read-only discovery and explicit import, then writable non-RAID, RAID 0, RAID 1, and RAID 10;
- ublk user-recovery handling using `UBLK_F_USER_RECOVERY` with `UBLK_F_USER_RECOVERY_FAIL_IO` for writable devices, durable intent replay, and correct flush/FUA propagation;
- stable identity from `/dev/disk/by-id` WWN/serial and sysfs; HBA IT/JBOD-mode validation; SMART through `smartmontools` or native SCSI pass-through;
- Unix-socket control API, systemd unit, udev tags, udisks2 automount protection, and packaging skeleton;
- tests on image-backed and `scsi_debug`-backed devices before using the physical SAS drives (owner believes five or six are connected; confirm first).

The gate requires:

- Ubuntu exposes OpenRAID volumes as ordinary block devices; ext4, XFS, and Btrfs format, mount, write, and crash tests pass;
- the same ublk path passes first in the Ubuntu Desktop VM with virtual disks, with `scsi_debug`/error injection covering injectable SCSI failures before physical SAS disks;
- killing/restarting the daemon under write load does not duplicate writes or silently acknowledge lost data; affected I/O fails and recovery is explicit;
- identity survives reboot and device renumbering; foreign mdadm/LVM/ZFS/Btrfs signatures are refused;
- all attached SAS drives are visible individually through the PCIe controller and are only written after the simulator/VM gates and data-ownership checks pass.

### Phase 3: macOS read-only adapter

Deliver:

- kext memory model, lock ordering, request lifecycle, and cancellation design;
- stable device identity mapping from IOKit/disk arbitration to OpenRAID member identity;
- read-only user client for discovery and I/O;
- first real test images exposed through the virtual block stack;
- diagnostic logging with rate limits and no user-data leakage.

The gate requires:

- imports/attaches of arrays only after explicit plan/apply;
- no auto-format or auto-write;
- clean failure when a member disappears or reports an error;
- no kernel panic across a defined removal/replug stress test;
- a signed build and reproducible install/uninstall steps on the lab Mac.

### Phase 4: macOS writable MVP

Deliver:

- non-RAID, RAID 0, RAID 1, and RAID 10 write paths;
- member removal and replacement flows;
- flush/ordered-write rules and error propagation;
- rebuild for mirrors as the first restartable job;
- reuse the Linux/control-plane API and `openraidctl` on macOS;
- a test image matrix with multiple filesystem types and partition layouts.

Do not add parity writes or in-place migrations in this phase. Stabilize the basic request and recovery lifecycle first.

### Phase 5: parity, recovery, and health

Deliver:

- RAID 4/5/6/6+ mapping and parity engines, validated first through the Linux ublk lane and then the macOS adapter;
- the chosen write-hole prevention mechanism and a written recovery proof sketch;
- full scrub/validate, parity verification, and reconstruction;
- degraded policy, rebuild/scrub job manager, throttling, checkpoints, and resume;
- SMART/health adapters for Linux/SAS and macOS, error counters, event stream, and local notifications;
- disk identity, certify/zero/quick-zero workflow, and first support-report generator.

This phase is where RAID becomes hard. Expected review topics:

- write ordering and flush propagation through the OS storage stack;
- a member returning with an old generation while still marked present;
- two failures during rebuild;
- timeout handling that distinguishes a slow disk from a failed one;
- cancellation during a partial stripe update;
- metadata update failure after data was acknowledged.

### Phase 6: Windows data plane

Deliver:

- x64 Storport miniport for root-enumerated virtual disks;
- SCSI command handling required by Windows disk management and filesystems;
- stable device identity and removal/arrival handling;
- service-to-driver control path and privileged installation;
- test-signed lab build and production-signing plan;
- Windows-specific fault, reboot, and Disk Management coexistence tests.

Use an **x64 Windows test VM** on a dedicated Hyper-V host for fast driver iteration. An ARM64 Windows guest can cover only user-mode smoke tests, not the x64 Storport driver. After the virtual-disk gates pass, validate the signed test build on the available **physical x64 Windows machine** with expendable storage. Begin with one virtual disk per array. Multi-volume arrays and optional filters come after the first storage path is reliable.

### Phase 7: product surface

Deliver:

- API schema v1 with capability discovery;
- plan/apply implementation with stable identity and generation preconditions;
- CLI with JSON output, stable exit codes, and clear human output;
- a Linux CLI/API client and Linux desktop client (toolkit and v1 scope TBD), plus native macOS and Windows apps for inventory, arrays, disks, jobs, health, and settings;
- email notification settings stored in the platform credential vault;
- Linux `.deb`/systemd/udev/udisks integration and signed macOS and Windows installers;
- launch daemon/service registration and uninstallers on all supported systems;
- user documentation, recovery guide, and known-limitations page.

### Phase 8: hardening and launch

Deliver:

- complete fault-injection matrix results;
- long-duration soak results on all three OS families;
- Linux kernel/ublk compatibility matrix, including the chosen Ubuntu floor and patched-kernel requirements;
- performance baseline and regression thresholds;
- security review of local IPC, privileged helpers, update path, and parsers;
- crash-recovery runbooks and a read-only emergency inspector;
- reproducible build or documented build environment, SBOM, signed tags, checksums;
- public beta with telemetry off and a clear data-loss warning;
- release notes that state supported hardware, OS versions, and exclusions.

## The workflow for one change

Use the same loop for every feature and bug:

1. **Describe the observable behavior.** Write an issue with the scenario, precondition, expected result, and what must never happen.
2. **Identify the owning layer.** Is this format, mapping/parity, state machine, platform adapter, daemon policy, or UI?
3. **Write or update the specification / acceptance criteria.**
4. **Add a failing test or counterexample.** For storage bugs, prefer a deterministic simulator case over a hardware-only reproduction.
5. **Implement in the lowest layer that owns the behavior.**
6. **Run unit, property, crash, and conformance tests.**
7. **Exercise the platform adapter in a VM or image-backed environment.**
8. **Only then run on sacrificial hardware for paths that require it.**
9. **Record the evidence and limitations in the PR.**
10. **Update user-visible docs and the recovery/ops notes.**

A bug fix is not complete when the symptom disappears. It is complete when the failure mode is captured by a test that would have caught it.

## CI and delivery pipeline

### Proposed checks

Currently wired in `.github/workflows/ci.yml` (see [`ci-release-gates.md`](ci-release-gates.md) for required-check names and gate details):

```text
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo deny check
python3 tools/ci/content_hygiene.py
MIRIFLAGS="-Zmiri-disable-isolation" cargo +nightly miri test -p openraid-core
cargo +nightly fuzz run odf_decode -- -runs=20000 -seed=1
cargo +nightly fuzz run odf_reseal -- -runs=20000 -seed=1
cargo +nightly fuzz run control_inputs -- -runs=20000 -seed=1
cargo +nightly fuzz run control_protocol -- -runs=20000 -seed=1
cargo test --manifest-path crates/openraid-ffi/Cargo.toml -p openraid-ffi
bash tools/ci/ffi_smoke.sh
```

Future platform lanes add their own jobs when those crates exist: `cargo test -p openraid-core --features proptest` (or equivalent property harness), `cargo test -p openraid-sim --features crash-matrix`, and `cargo test -p openraid-ublk --features ublk-integration`.

### Pipeline stages

| Stage | Runs on | Blocking? | What it proves |
| --- | --- | --- | --- |
| Content and hygiene check | Hosted CI, every PR | Yes | Formatting, lint, prohibited files/strings, no third-party binaries or private data in the build graph |
| Core unit/property tests | Linux hosted runner, every PR | Yes | Mapping, parity, metadata, state transitions, public API behavior |
| Deterministic simulation matrix | Linux hosted runner, every PR + nightly exhaustive | Yes | Member loss, stale rejoin, interrupted writes, reboot, metadata corruption |
| Fuzzing | Nightly; minimized corpus on PR | Nightly failure blocks release | Parser and protocol robustness |
| Linux compile/package | Ubuntu hosted runner, every PR | Yes | Core/daemon/ublk build, `.deb` assembly, systemd/udev unit lint |
| Linux ublk integration | Ubuntu VM with a supported kernel and `ublk_drv`, protected branch/nightly | Yes for release | Real block device I/O through ublk, ext4/XFS/Btrfs, daemon-kill recovery, flush/FUA behavior, udev/udisks2 cooperation |
| macOS compile/package | macOS hosted runner, every PR | Yes | Swift/Objective-C++/core build, app signing dry run, no kext runtime |
| Windows compile/package | Windows hosted runner, every PR | Yes | WDK build, .NET build, installer assembly, test-sign checks |
| Linux hardware lane | Dedicated, heat-limited Ubuntu desktop with PCIe SAS controller and five or six SAS drives, manually powered sessions | Yes for release, not nightly | IT/HBA mode, independent SAS disks, SMART/temperature, SCSI error/hot-plug handling, four-to-six-drive topologies |
| macOS kernel tests | Self-hosted dedicated Mac, protected branch/nightly | Yes for release | Real IOStorage stack, kext load/unload, image-backed I/O, removal stress |
| Windows kernel tests | Dedicated Windows VM on separate test host, protected branch/nightly | Yes for release | Storport I/O, Disk Management coexistence, driver verifier, VHDX-backed tests |
| Hardware soak | Always-on lab machines or image-backed/VM soak; do not use the heat-limited Ubuntu desktop as a 24/7 runner | Yes for release | Real controllers, enclosures, hot-plug, power loss, long rebuilds, thermal recovery |
| Release signing | Protected tag job only | Yes | Linux package/repository signing; Developer ID/notarization on macOS; Authenticode/driver attestation on Windows |

Secrets for signing and notarization must be available only to protected release jobs, never to pull-request workflows. A PR must not be able to alter which artifacts are signed or where they are published.

### Artifacts

Every candidate release should produce:

- source tag and commit digest;
- build environment/toolchain manifest and SBOM;
- Linux packages (`.deb` first) with systemd units, udev rules, and signed repository metadata;
- macOS package with signed app, kext, helper, and notarization ticket;
- Windows package with signed binaries, drivers, and catalog;
- SHA-256 checksums and a signed release manifest;
- test report summary with OS versions, hardware, and known exclusions;
- format-version and downgrade compatibility statement.

## Test strategy

### Test pyramid

| Layer | Examples | Purpose |
| --- | --- | --- |
| Unit | GF multiply, stripe offset, header checksum, state transition | Fast, exact, exhaustively reviewable |
| Property/model | Random geometries; arbitrary 1/2 missing disks; mapping vs independent oracle; metadata round-trip | Find boundary bugs before they reach a device |
| Fuzz | Metadata parser, plan decoder, control API, CLI parser | Robustness against malformed or hostile input |
| Deterministic simulation | All I/O/flush interleavings under a documented model; torn writes; delayed writes | Crash consistency and recovery proof |
| VM/integration | Linux ublk arrays with ext4/XFS/Btrfs and udisks2; VHDX and disk-image arrays; format/mount via NTFS/ReFS/APFS/HFS+; Disk Management/Disk Utility coexistence | Real OS storage stack without hardware risk |
| Hardware | Hot-unplug, controller resets, power cuts, SMART error injection, rebuild at scale | Real-world nondeterminism and performance |
| Performance | Sequential/random I/O, mixed workload, degraded reads, parity RMW, rebuild interference | Regression detection and capacity planning |

### Required scenarios

- Every supported RAID level at minimum and larger member counts.
- Missing one member; missing two members where the level permits.
- Member with stale generation; duplicate UUID; wrong-role member; truncated member; member replaced by a larger or smaller device under the same OS name.
- Read error, write error, short write, timeout, device reset, surprise removal, and reinsertion at each I/O stage.
- Reboot/power loss before metadata commit, after metadata commit but before data, and between data and parity writes.
- Rebuild pause/resume; reboot during rebuild; cancel; member failure during rebuild.
- Scrub detecting and reporting mismatches without silently "fixing" data when the correct copy is ambiguous.
- Plan/apply race: array changes between preview and confirmation.
- Linux: kill/restart the ublk worker during reads and writes; verify `FAIL_IO` recovery and no duplicate writes; exercise flush/FUA, udev/udisks2 automount prevention, mdadm/LVM signature refusal, and a PCIe HBA reset or single-disk removal.
- Cross-OS ODF handoff: create and populate an array on Linux, export it, import it read-only on macOS and Windows, and verify member identity/metadata and raw data with an independent checksum before relying on any filesystem.
- Malicious inputs: oversized names, embedded path separators, invalid UTF-8, negative/overflowing sizes, malformed protobuf, truncated metadata.
- Upgrade and downgrade with format-version gating.

### Data-loss safety testing

Before any write-capable release:

- test with identifiable patterns and checksums recorded outside the array;
- keep the independent oracle and a copy of the original test images;
- verify that every acknowledged write survives the documented crash model;
- verify that recovery never chooses a lower-generation metadata record without an explicit rule;
- test refusal paths as carefully as success paths.

## Hardware lab and test fleet

The initial lab uses separate, disposable physical and virtual lanes. No test lane holds irreplaceable data, and no test writes touch the primary system or data volumes.

### Physical lanes

- **Linux on-demand SAS lane.** An Ubuntu desktop with a PCIe SAS controller/backplane in IT/HBA/JBOD mode and at least four SAS drives (five or six planned). It is heat-limited and is powered only for scheduled test sessions, with SMART temperature checks before and after; it is not a 24/7 runner. Verify kernel 6.0+ with `ublk_drv`, and that the controller exposes each attached disk individually. This is the earliest physical lane after Phase 2 gates pass.
- **Additional SAS enclosure lane.** A four-drive SAS bay once its HBA and host are known. It must expose individual disks. A hardware-RAID enclosure that presents one aggregate disk is not useful for OpenRAID's member handling.
- **macOS lane.** A dedicated Apple Silicon Mac with image-backed virtual disks for initial kext and crash tests. A separate expendable test volume is used only after the read-only and write gates; never the primary system or data volume. Keep a recovery/installer path for the test OS.
- **Windows x64 hardware lane.** A physical x64 Windows machine is available for driver validation. VM qualification comes first; physical hardware is required for real controller, power-loss, and performance tests. Record the Windows build, Secure Boot/test-signing state, storage controller, and available expendable disks at the first session. Do not use the primary system disk or data disks for destructive tests.
- All physical test drives are expendable, labelled **OPENRAID DESTRUCTIVE**, and recorded in a lab log. At least four drives are required per destructive lane for RAID 6/6+ and RAID 10; five or more allow hot-spare and larger-member-count tests.
- A network-isolated test machine or VM is used whenever software outside the project must be executed for behavioral comparison. Keep test execution separate from development and signing credentials.
- Power control (smart plug or manual switch) and a serial/remote console are required for unattended crash testing.

### Virtual lanes

- **Linux ARM64 guest:** an Ubuntu Desktop VM for rapid ublk, CLI/API, filesystem, and daemon-restart tests on virtual disks. It cannot cover a physical SAS HBA, SMART, controller resets, hot-plug, or real power loss.
- **Windows ARM64 guest:** useful for user-mode app, service, CLI, installer, and UI smoke tests. It cannot load the x64 Storport driver.
- **Windows x64 guest:** a dedicated x64 Windows 11 VM on a Hyper-V host for test-signed driver installation, VHDX-backed arrays, Disk Management coexistence, and driver verifier.
- Snapshot a VM before installing a test kernel, daemon, or driver. Use separate virtual disks and never pass through host physical disks or personal data.
- A VM pass is a functional gate, not hardware qualification. A heat-limited or intermittently available machine is never the only soak-test host.

### Hardware matrix

At minimum, qualify:

- a Linux PCIe SAS controller/backplane exposing every attached SAS disk independently (five or six drives to confirm);
- direct-attached SATA and NVMe;
- at least two different USB or Thunderbolt storage transports;
- internal and external enclosures;
- 512e and 4Kn devices;
- SSD and spinning disk;
- arrays across multiple controllers, where supported by the OS.

Controller resets, sleep/wake, surprise removal, and enclosures that reorder device numbers are more important than adding another benchmark chart.

## Signing, packaging, and release

### Linux

- Ship Ubuntu `.deb` packages first, with a systemd service, udev rules, Unix-socket permissions, and a clear dependency check for a kernel with `ublk_drv`. Do not bundle or build a custom kernel module for v1.
- Sign package and repository metadata with a project-controlled key; publish reproducible-build guidance and checksums.
- Package `smartmontools` as a recommended/optional health provider initially rather than assuming every system has it. Track the license and integration boundary.
- Test install, upgrade, rollback, and uninstall on clean Ubuntu VMs without destroying member metadata. A failed package operation must never format or delete an array.
- Keep a supported Ubuntu/kernel matrix. If `ublk_drv` is unavailable or fails the compatibility floor, fail with an actionable message rather than silently falling back to mdadm.

### macOS

- Developer ID signing for app, helper, daemon, and kext; hardened runtime where applicable.
- Notarization and stapling for the app/installer.
- Kext installation and approval through the user-visible macOS mechanism. Do not claim silent installation or bypass Gatekeeper.
- LaunchDaemon and LaunchAgent plists installed in the documented system locations with least privilege.
- A clean uninstall path that stops services, unloads drivers only when safe, and preserves data volumes.

### Windows

- Authenticode signing for executables and installers.
- Microsoft-compatible driver signing for production; test signing in the lab only.
- x64 first. ARM64 only if a real, separately staffed port is approved.
- A per-machine installer with explicit upgrade/uninstall behavior. The user-facing installer should not silently remove competing storage software; it should explain conflicts and refuse safely.
- Code signing and driver catalogs must cover exactly the shipped binaries and be verified in a clean VM.

### Release gates

A release candidate cannot ship until:

- all blocking CI and simulation tests pass;
- no open critical or high severity data-loss, privilege-escalation, or kernel-stability findings;
- the contribution, license, and originality audit is complete;
- legal review of format, name, licenses, and third-party dependencies is current;
- the recovery runbook has been exercised on a deliberately degraded lab array;
- signed artifacts are installed, upgraded, and uninstalled on clean VMs for Linux, macOS, and Windows;
- the supported Linux kernel/ublk matrix and macOS/Windows driver signing checks are current;
- release notes clearly state unsupported features and platforms.

## Risks and mitigations

| Risk | Consequence | Mitigation |
| --- | --- | --- |
| macOS changes kext policy or signing requirements | Driver cannot ship on the target OS | Phase 0 spike; track KDK/OS policy; define a non-block product fallback before promising boot/block parity |
| Windows driver signing or attestation is delayed | No production Windows support | Start signing-account work in Phase 0; use test VMs and a dedicated lab; scope x64 first |
| Linux `ublk` has kernel-version gaps, bugs, or performance/recovery limits | No reliable Linux data plane or a late architecture change | Phase 0 spike on the Ubuntu desktop; support a patched kernel floor; use `FAIL_IO` recovery and test flush/FUA; keep a blk-mq/device-mapper target as the explicit fallback |
| Linux storage is fragmented across distros and HBA modes | Setup confusion and unusable controllers | Target Ubuntu first; require IT/HBA mode; auto-detect and explain hardware-RAID controllers; keep the adapter behind a narrow OS interface |
| VM guest architecture or virtual-disk behavior does not match the target hardware | False confidence or a driver that cannot load | Check guest architecture before assigning a lane; ARM64 guests test user-mode/Linux ublk only; use an x64 Windows VM for Storport and physical SAS hardware for HBA/SMART/power-loss tests |
| Ubuntu test host is heat-limited and intermittently powered | No always-on Linux hardware CI/soak; test windows and repeatability suffer | Treat it as an on-demand supervised lane; record SMART/enclosure temperatures; group tests per power cycle; use always-on hosts or image-backed soak until cooling is improved |
| RAID 5/6 write hole or torn metadata | Data loss | Write-intent/journal design; default write-through; exhaustive crash simulation before real disks |
| Core cannot be linked safely into a kernel | Architecture change late | Build a minimal no-op driver with the shared core in Phase 0; keep a documented fallback |
| Cross-platform APFS/HFS+ expectation gap | Users expect a feature OpenRAID cannot legally or practically provide | State the Windows filesystem scope early; keep optional filesystem integration separate |
| Scope creep into boot support, conversion, or third-party format compatibility | Schedule and correctness collapse | Keep them out of 1.0; require a separate design and legal review to enter |
| Unverified contribution origin | License or copyright exposure | Require DCO sign-off, original or compatibly licensed work, dependency review, and rejection of third-party binaries or assets |
| Test hardware not truly sacrificial | Personal data loss | Dedicated labeled devices; images/VMs first; no write paths on desktop volumes during development |
| Name conflict | Rebranding and wasted launch work | Trademark search and clearance before public repository launch |

## First ten actions

1. **Review licenses, name availability, and the public release plan.**
2. **Clear the name** or choose a fallback.
3. **Stand up the lab**: dedicated Mac test setup, the available Ubuntu Desktop and Windows 11 VMs (snapshot and verify their architectures and guest kernels), an x64 Windows test VM, the physical x64 Windows test machine, the Ubuntu desktop with the PCIe SAS controller and its five or six SAS drives (confirm the count), additional sacrificial disks, labels, and a written ownership log. Confirm the Ubuntu drives contain nothing needed and identify expendable storage on the Windows machine.
4. **Run the three platform feasibility spikes** — Linux ublk, macOS kext, and Windows Storport — and record exact signing/consent steps. On Ubuntu, confirm kernel/`ublk_drv` support, whether the SAS controller exposes every attached disk individually, and what drive temperatures look like during a short session.
5. **Write ODF v1 invariants and state table**, then review them for ambiguities.
6. **Create the Rust workspace and C ABI skeleton.**
7. **Implement a small independent RAID oracle and the first conformance vectors** for RAID 0, 1, and 5.
8. **Build the deterministic simulator** with crash points and member-loss injection.
9. **Draft the plan/apply control API** and a simulator-backed `openraidctl` proof of concept.
10. **Set up CI**, including license and originality hygiene, unit/property tests, fuzz smoke tests, Linux ublk integration checks, and compile jobs for all three platforms.

The first deliverable that matters is not a GUI screenshot. It is a reproducible test showing that an array survives an arbitrary permitted disk failure and an interrupted write without silent data loss.
