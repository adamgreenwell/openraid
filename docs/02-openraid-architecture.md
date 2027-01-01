# OpenRAID architecture

**Status:** proposed architecture for review. The portable core's ODF, mapping, parity, recovery, state-machine, and simulator layers are implemented under `crates/`, along with the job-facing part of the control API, a Unix control daemon (`openraidd`), and a read-only macOS member identity-mapping package (`macos/OpenRAIDIdentity`); the storage service, platform adapters, drivers, clients, and packaging described here are not implemented yet.

## Design goal

OpenRAID 1.0 should be a dependable, free software RAID system for data volumes on **Linux, macOS, and Windows**. It must be understandable and testable independently of any kernel, and it must never hide a destructive operation behind a vague confirmation.

The target is a coherent, dependable storage system with the core workflows users expect from desktop RAID management. The project owns:

- the OpenRAID Disk Format (ODF) specification;
- the RAID mapping, parity, rebuild, and recovery state machines;
- the privileged control service and local API;
- a Linux userspace block adapter and macOS/Windows storage drivers;
- original CLI and desktop clients;
- packaging, recovery tools, tests, and documentation.

The project does not own or reimplement the operating system's filesystem drivers, the user's data, or third-party storage interfaces.

## Compatibility boundary

| Area | OpenRAID 1.0 position |
| --- | --- |
| User-visible capabilities | Broad parity for data-volume creation, health, verification, rebuild, and recovery workflows |
| Arrays created by other RAID products | **Not readable or writable.** ODF v1 is an original format. A later read-only importer would be a separate project |
| Other products' control ABIs / IOCTLs | **Not duplicated.** OpenRAID defines its own versioned control API and driver interface |
| Desktop UI | Original UI. Functional affordances may overlap; pixels, wording, icons, and layouts do not |
| CLI | Original `openraidctl` command set built around the OpenRAID domain model |
| Native filesystems | Use native OS drivers: ext4/XFS/Btrfs/FAT/exFAT on Linux, APFS/HFS+ on macOS, NTFS/ReFS/exFAT on Windows |
| APFS/HFS+ on Windows | Out of the initial data path. Optional later integration with a separately licensed open-source filesystem driver if one passes legal, security, and compatibility review |
| Linux mdadm/LVM/ZFS/Btrfs arrays | Not wrapped or replaced in v1. A later read-only inventory/import path may be considered; the OpenRAID storage engine remains ODF-based |
| Booting from OpenRAID | Post-1.0 project. Data volumes first |
| Licensing, activation, telemetry | Not implemented. OpenRAID is free software with no feature activation and no telemetry enabled by default |
| Cross-platform array sharing | ODF metadata is platform-neutral; mounting the contents still requires a filesystem the relevant operating systems understand. Each OS/version pair is a release gate, not a claim derived from format portability alone |

### Why the on-disk format must be original

An on-disk format is an executable safety contract. A parser bug can reinterpret a member, format, or stripe map and corrupt an array. OpenRAID therefore defines its own format from an explicit specification rather than borrowing another product's layout.

ODF v1 should be fully documented before driver write support. Interoperability with another product's arrays, if ever pursued, must be a separately staffed, read-first effort. It should not leak into the 1.0 core.

## Domain model

Use a small vocabulary consistently across specs, APIs, drivers, tests, and UI.

| Entity | Meaning |
| --- | --- |
| **Member** | A physical block device or stable physical partition reserved for OpenRAID. Identity is based on a generated member UUID plus device fingerprint (serial/WWN when available, capacity, and interface), not on a transient `/dev/diskN`, `/dev/sdX`, `/dev/ublkbN`, or Windows disk number |
| **Array** | An ordered set of members with a RAID level, stripe geometry, and state. Members may be present, missing, failed, rebuilding, or retired |
| **Volume** | A named logical block device backed by an array extent. The OS partitions and formats the volume |
| **Plan** | A side-effect-free description of an intended operation, including preconditions, affected bytes/devices, and the confirmation required |
| **Job** | A long-running operation such as scrub, rebuild, certify, or zero, with progress, pause/resume, and a durable result |
| **Event** | An ordered notification of state change: member arrived/departed, array degraded, job progress, warning, or error |

A RAID manager benefits from separating the member group from the volumes it exposes. OpenRAID keeps that separation so multiple volumes per array remain possible. For the first writable prototype, **one array exposes one volume**; the on-disk schema should leave room for multiple volume extents without requiring a format break later.

## System shape

```mermaid
flowchart TB
    subgraph Clients["Unprivileged clients"]
        UI["OpenRAID desktop apps<br/>Linux / macOS / Windows"]
        CLI["openraidctl"]
        Automation["scripts / monitoring"]
    end

    subgraph Control["Privileged control plane"]
        API["Versioned local API<br/>Unix socket or named pipe"]
        Daemon["openraidd / OpenRAID Service"]
        Planner["Plan + authorization<br/>device identity, preconditions"]
        Jobs["Job manager<br/>scrub / rebuild / certify"]
        Events["Event stream + redacted diagnostics"]
    end

    subgraph Core["Portable, OS-independent core"]
        Format["ODF layout + metadata parser"]
        Mapper["RAID 0/1/4/5/6/6+/10 mapping"]
        Parity["Parity + reconstruction"]
        State["Recovery, rebuild, dirty-intent state machines"]
        Sim["Simulator + conformance vectors"]
    end

    subgraph Drivers["Platform data plane"]
        Linux["Linux ublk userspace adapter<br/>runs with the daemon core"]
        Mac["macOS OpenRAID.kext<br/>IOKit / IOStorageFamily"]
        Win["Windows OpenRAID Storport miniport"]
    end

    subgraph OS["Operating system"]
        Block["Virtual block volumes"]
        FS["Native filesystem drivers<br/>ext4, XFS, Btrfs, APFS, HFS+, NTFS, ReFS, exFAT"]
        Devices["Physical member devices"]
    end

    UI --> API
    CLI --> API
    Automation --> API
    API --> Daemon
    Daemon --> Planner
    Daemon --> Jobs
    Daemon --> Events
    Daemon <--> Core
    Core --> Linux
    Core --> Mac
    Core --> Win
    Linux --> Devices
    Mac --> Devices
    Win --> Devices
    Linux --> Block
    Mac --> Block
    Win --> Block
    Block --> FS
```

The diagram places the portable core on both sides of the kernel boundary. The same source library is compiled as a normal user-space build for the daemon, simulator, and Linux adapter, and as a restricted build linked into the macOS and Windows drivers. On Linux the core and the ublk server run in the daemon process, and `ublk` is the kernel boundary. The platform adapter is responsible for memory, locking, threads, block-device enumeration, and registration with the OS storage stack; it must not contain a second RAID implementation.

## Portable core

### Language and boundary

The proposed core language is **Rust** with a deliberately restricted kernel profile:

- `no_std` core with no operating-system calls and no ambient global state;
- caller-owned buffers and workspaces, so the kernel adapter controls allocation;
- fixed-width, explicitly endian-encoded on-disk structures;
- a versioned C ABI for the platform shims, with opaque handles;
- panics are aborting and must never unwind across the FFI boundary;
- unsafe code is limited to reviewed, documented boundary modules.

Rust is a good fit for parser and arithmetic safety, testing, and a single implementation used by simulation and production. Linux uses the ordinary user-space build, so it does not depend on a freestanding-to-kernel toolchain. Rust does not eliminate the need for careful kernel design on macOS and Windows: the Phase 0 spike must prove that a freestanding static library links and runs in the chosen kext and Storport toolchains. If that cannot be made boring and auditable, the fallback is a small C or C++ driver implementation validated against the same language-neutral test vectors. The project should not keep two production RAID engines.

### Module responsibilities

| Module | Responsibility | Deliberately not responsible for |
| --- | --- | --- |
| `format` | ODF header/body encoding, checksums, member identity, generation rules, validation, upgrade policy | Disk discovery or filesystem parsing |
| `mapping` | Logical-to-physical mapping for each supported RAID level, geometry validation | I/O scheduling |
| `parity` | GF arithmetic, RAID 5/6/6+ parity generation, single/double reconstruction, verification helpers | Choosing which member is failed |
| `state` | Array states, dirty-intent records, import policy, degraded policy, rebuild/scrub progress, deterministic state transitions | Kernel locking, UI text |
| `jobs` | Rebuild, scrub, certify, and zero work-unit planning; throttle and resume checkpoints | Actually executing device I/O |
| `planner` | Side-effect-free validation and size/usable-capacity calculations; prepared destructive plan | Authenticating the caller |
| `sim` | In-memory and file-backed test devices, crash/fault injection, model checking harness | Production driver code |

### RAID level semantics

The specification must pin down each level independently of any existing implementation.

| Level | Data layout | Fault tolerance | Notes |
| --- | --- | --- | --- |
| Non-RAID | One member, one logical address space | Member failure only | Managed format still gives identity, health, and recovery metadata |
| RAID 0 | Stripe across all members | None | Fast, no recovery. UI must state clearly that one failure loses the array |
| RAID 1 | Identical copies on every member | All but one member | Read preference and primary-member concept must be specified; mirror split is explicit |
| RAID 4 | Stripe across N-1 data members, one dedicated parity member | One member | Parity member is a bottleneck; retained for functional parity and test coverage |
| RAID 5 | Data and single parity distributed across members | One member | Partial-stripe writes need a durable write-intent or journal protocol |
| RAID 6 | Data and two parity blocks distributed across members | Two members | P+Q or an equivalent documented erasure code; recovery arithmetic must be independently tested |
| RAID 6+ | Data striped across N-2 data members; two dedicated parity members | Two members | Dual parity on dedicated drives rather than distributed across every member. This can suit SSD arrays by concentrating parity writes; OpenRAID defines its own layout |
| RAID 10 | Striped across mirrored member pairs | One per mirror pair, subject to pair placement | Member ordering and pair definition are part of the plan, not an accident of enumeration |

RAID is not a backup. The UI, docs, and destructive-operation warnings must say so.

## ODF v1: provisional invariants

The exact byte layout is a Phase 1 deliverable and requires its own review. The following invariants are more important than the first field offsets.

1. **One authoritative specification.** Every on-disk structure has a version, size, endianness, checksum, and validity rule. Unsupported versions are rejected read-only.
2. **A member is self-describing enough to be identified safely.** A member records its member UUID, array UUID, role, format version, and enough geometry to avoid treating random data as an array.
3. **Metadata is replicated and integrity-checked.** At least two independently checksummed superblock copies are stored at fixed locations that cannot overlap filesystem data. Updates allocate a new generation, flush it, and only then make it authoritative.
4. **Generation numbers are monotonic.** Import chooses among valid records deterministically. Equal-generation disagreement, stale members, and split-brain candidates become explicit recovery states, not silent guesses.
5. **Reserved metadata never moves silently.** The format documents the exact bytes consumed on every member. Capacity calculations and partition tools use the same source of truth.
6. **No writes without a durable intent.** Parity-changing operations and multi-device metadata transitions use a write-intent or journal record. The recovery code must be able to tell whether data or parity was in flight.
7. **Degraded means careful.** The default mount policy for a degraded array is read-only. A write-enabled degraded mount is an explicit, logged administrative choice, not an automatic side effect of attaching a disk.
8. **No auto-format and no forced import.** Unknown metadata, a foreign partition table, or an ambiguous member set stops the operation and produces a read-only diagnostic.
9. **Data blocks are filesystem-neutral.** OpenRAID does not put filesystem-specific assumptions into the data area. Filesystem features are handled by the OS and, where necessary, by a separate adapter.
10. **Versioning is separate from product versioning.** A newer application can refuse writes to a newer format while still offering read-only inspection. Downgrades check format compatibility before installation.

### Write path principles

- Default to ordered, write-through behavior. Do not add a write-back cache until the journal and recovery tests justify it.
- Full-stripe writes can compute parity without a read-modify-write cycle. Partial-stripe writes need a documented protocol that prevents the RAID 5 "write hole."
- Data, parity, intent records, and metadata must have an explicit write order and flush discipline. "The filesystem will flush it" is not a storage guarantee.
- Rebuild and scrub are restartable jobs with checkpoints. A reboot during rebuild must not require a full restart if the intent bitmap and progress record are valid.
- A read error on one member is not immediately a failed disk. Retry, identify whether the error is transient, and reconstruct only when the array state allows it.
- A write error, timeout, or member disappearance moves the member to a quarantined/failed state. Re-admission requires an explicit plan and is never an automatic consequence of replugging a device.

The journal design, logical block size, default stripe unit, alignment rules, and cache policy are **open decisions** in Phase 1. They should be settled by simulation and adversarial review before they are frozen into driver code.

## Control plane

### Separation of privilege

The GUI, CLI, and automation clients are unprivileged. Only the platform service opens privileged driver control channels. The service speaks a documented local API and exposes no TCP/UDP listener by default.

Client-to-service transports:

- **macOS:** a launchd-managed daemon with a protected Unix-domain socket or XPC service. Peer credentials and code-signing requirements are checked for privileged clients. The app and CLI share the same API.
- **Windows:** a Windows Service with a named pipe whose DACL restricts access to the intended users and service SID. The GUI does not run as administrator for read-only monitoring.

Authentication and authorization details are platform-specific. Protocol messages are not.

### API shape

Use a versioned, generated schema (Protobuf is the working proposal) for:

- `ListDevices`, `ListArrays`, `GetArray`, `ListVolumes`, `GetJob`, `GetEvents`;
- `PlanCreateArray`, `PlanDeleteArray`, `PlanEraseVolume`, `PlanAddMember`, `PlanRemoveMember`, and other side-effecting operations;
- `ApplyPlan` with the plan ID, a short expiry, and the caller's confirmation;
- `StartScrub`, `StartRebuild`, `PauseJob`, `ResumeJob`, `CancelJob`;
- `SubscribeEvents` for a long-lived event stream.

Every destructive operation follows **plan → review → apply**. A plan records:

- the exact member identities and observed generation/state;
- what will happen to metadata, partitions, and data;
- estimated capacity or rebuild cost;
- warnings and irreversible consequences;
- a digest that the client must approve.

If a device is removed and replaced by a different device with the same OS name, the plan fails its identity check. If an array changes state between plan and apply, the service rejects the plan and asks for a new one.

### Client model

The macOS app can use SwiftUI plus an AppKit bridge for mature table, outline, and menu-bar patterns. The Windows app can use .NET 8 with WPF or another supported native desktop stack. On Linux, `openraidctl` and the local API come first; a GTK4/libadwaita app or a shared Tauri-style shell can follow. A single cross-platform UI framework is not required: sharing semantics through the API is more valuable than sharing toolkits.

The CLI should be scriptable with stable exit codes and machine-readable output:

- `0` success;
- `64` usage error;
- `65` refused because preconditions failed;
- `75` resource busy / temporarily unavailable;
- `77` permission denied;
- a separate documented range for storage/data-integrity errors.

Human text is not a stable interface. JSON output and the API version are.

## Platform storage adapters

### Linux

The proposed v1 Linux data plane is a **userspace block device using Linux's `ublk` framework**, available from Linux 6.0 onward with the `ublk_drv` module. ublk forwards I/O on a standard `/dev/ublkbN` block device to a userspace server through io_uring. The [Linux kernel ublk documentation](https://docs.kernel.org/block/ublk.html) notes that this keeps virtual block drivers out of the kernel: they can be written in ordinary languages, updated independently of the kernel, debugged with normal tools, and a server crash does not panic the machine. That is a strong fit for the shared core and makes the Ubuntu desktop with the PCIe SAS controller and five or six SAS drives (exact count to confirm) the fastest safe, on-demand route to real-disk validation.

The current Ubuntu lane is heat-limited and powered only for supervised sessions. It is useful for early hardware integration, but it is not an always-on CI or soak host; long-running Linux soak tests must use an always-on machine or image-backed environments.

Proposed shape:

- **Data path:** the privileged `openraidd` service supervises an `openraid-ublk` worker built from the portable core. Each exposed volume appears as a normal kernel block device. Linux filesystems, partitioning tools, and applications see an ordinary disk; OpenRAID does not parse or own the filesystem.
- **Identity and discovery:** member identity comes from `/dev/disk/by-id` (WWN/serial where available), sysfs topology, and capacity/model fingerprints. `/dev/sdX` and `/dev/ublkbN` are session-local I/O names, never stored identifiers.
- **HBA mode:** the PCIe SAS controller must be in IT/HBA/JBOD mode and expose every attached disk independently. A controller presenting one hardware-RAID virtual disk is outside OpenRAID's data path. Linux exposes these as SCSI disks; `smartmontools` or native SCSI/ATA pass-through supplies SMART and health data.
- **Service integration:** a systemd unit starts the daemon; a Unix-domain socket under `/run/openraid/` is restricted to an `openraid` group; udev properties identify OpenRAID virtual disks. A udev/udisks2 integration must prevent desktop automounters from mounting or formatting an array before the daemon has assembled it. Foreign mdadm/LVM/ZFS/Btrfs signatures are reported and refused, never silently claimed.
- **Failure semantics:** writable ublk devices should use `UBLK_F_USER_RECOVERY | UBLK_F_USER_RECOVERY_FAIL_IO`. If the server dies, the kernel fails affected/new I/O rather than blindly reissuing writes that might not be idempotent. systemd restarts the daemon, which validates the ODF state and replays durable write-intent records before ending recovery. Reissue flags are acceptable only for read-only devices or a proven idempotent path. Flush and FUA must be carried through to every member and tested on the chosen kernel; the team must track ublk fixes and publish a supported kernel floor.
- **No custom Linux kernel module in v1:** `ublk` is the proposed kernel boundary. If the Phase 0/throughput spike shows that ublk cannot meet the durability, recovery, or performance bar, the fallback is a purpose-built blk-mq kernel driver or device-mapper target around the same core. Wrapping mdadm/LVM as the storage engine is not the fallback, because it would discard ODF and cross-platform portability.
- **Boot:** not part of v1. A userspace ublk server must be running before a root filesystem can be mounted from it, which requires a separate initramfs/root-integration design.
- **Desktop UI:** the CLI and local API are required Linux deliverables first. A Linux desktop client can follow through the same API, using GTK4/libadwaita or a shared Tauri-style shell; the toolkit choice is still open.

Linux already has mdadm, LVM, ZFS, and Btrfs. OpenRAID's reason to exist there is not that Linux lacks RAID; it is the open, cross-platform ODF format and the unified inventory, health, rebuild, and recovery experience across Linux, macOS, and Windows. Existing native Linux arrays are not imported in v1.

### macOS

> **Status note:** The Phase 0 evaluation is reassessing this section under [ADR 0004](decisions/0004-macos-driverkit-data-plane.md) (Proposed). Kext distribution requires a kext-enabled Developer ID that the current individual developer account does not have, and Apple Silicon kexts require users to reduce boot security. DriverKit 27.3 adds a software-controller mode to `SCSIControllerDriverKit`, so the proposed direction is now a DriverKit software SCSI controller on macOS 27.3 or newer. The kext description below remains the original proposal until that ADR is accepted.

The proposed v1 data plane is a storage kernel extension using IOKit and the IOStorageFamily stack, exposing original virtual block media to the system. This keeps filesystems and disk arbitration working normally. The design must validate, not assume:

- current Apple requirements for signing, entitlements, notarization, and user approval of a kext on the target macOS releases;
- whether a kext can be installed and loaded on Apple Silicon without requiring the user to reduce security in a way that makes the product impractical;
- the supported deployment matrix and the minimum kext support floor;
- how the driver handles APFS/HFS+ partition changes performed by Disk Utility and system tools.

DriverKit is attractive for long-term platform fit, but the project must not claim a block-device capability that the relevant DriverKit families do not provide. A Phase 0 feasibility spike should produce a signed, no-op virtual block device on the test Mac and document the exact user consent flow before core work depends on it.

OpenRAID must coexist with storage drivers already present in macOS. It must register its own IOKit provider classes and its own on-disk type GUIDs, must not claim or match another product's existing media content hints, and must not try to replace or unload system drivers. Supporting other RAID formats remains outside v1.

If kernel-extension installation is not acceptable for the chosen supported OS matrix, the fallback is a different product shape: a user-space storage engine exposed to macOS through a supported file-provider or filesystem mechanism. That would not be block-level or boot-capable parity. It should be treated as a scope change, not quietly substituted.

### Windows

The proposed v1 data plane is a root-enumerated **Storport virtual miniport** that exposes arrays as virtual SCSI disks. Windows sees ordinary disks; GPT partitions, NTFS/ReFS/exFAT, and standard disk management continue to work. This avoids making a filesystem filter part of the initial core.

An optional volume/disk filter may be added later for capabilities that require sitting above file activity, such as FSEvents-style indexing or special boot/status handling. It must not duplicate the RAID engine.

Windows-specific gates:

- x64 first. ARM64 is a separate build, test, and signing project; it is not in the initial scope.
- Drivers need Microsoft-compatible signing, including attestation/WHQL as required by distribution policy. Development and lab machines may use test signing; end users must not.
- The service and any privileged helper need a least-privilege installation and uninstall design.
- APFS/HFS+ are not native Windows filesystems. Windows v1 should not promise them. A later optional driver integration must be independently licensed and must not borrow code from another product.

### Shared driver contract

The core exposes a small interface to each adapter:

- decode/validate a member and describe available arrays without writing;
- plan and execute mapping for a logical request;
- allocate and use caller-provided parity/scratch workspaces;
- record and replay write-intent records;
- produce deterministic state transitions for job and failure handling.

The adapter owns:

- device discovery and stable identity hints;
- in-memory locks, request queues, timeouts, and cancellation;
- DMA/bounce-buffer handling and scatter/gather conversion;
- registration with the OS storage stack;
- rate limiting of logs and health telemetry.

Driver concurrency must be designed before it is coded. A simple rule set is preferable: one serialized state-transition lock per array, no blocking device I/O while holding it, and per-member queues with bounded work. The design review must look for lock inversion between metadata flush and data completion.

## Safety, security, and observability

### Destructive-action rules

- No write path is enabled for a real device until the simulator, VM, and a dedicated sacrificial hardware device pass.
- Every write operation names members by stable identity and verifies observed state/generation at apply time.
- The service refuses operations on disks that contain unrecognized partition tables or foreign RAID metadata.
- "Zero," "quick zero," "certify," "erase," "delete," and "retire" are separate verbs. "Quick zero" must not be labeled secure erase.
- The array is marked dirty and the intent record is durable before the first destructive change.
- A background operation can be paused or cancelled without leaving the array in an ambiguous state. The UI must show what cancellation means for each job.
- Import of a degraded or partial array requires explicit selection of the intended member set.

### Protection against accidents

- A volume-level `protected` flag (similar to a safeguard) prevents ordinary erase/delete until an explicit unlock step. It is a usability guardrail, not encryption.
- A confirmation token is bound to the exact plan digest and expires quickly.
- The service logs who/what requested each mutation when the platform can identify the peer.
- Diagnostics bundles redact serial numbers, usernames, network paths, and email credentials by default.

### Network behavior

The initial product has no listening network service and no telemetry. Updates, email notifications, and optional health reporting are explicit integrations:

- update checks require a documented signed feed and never run silently as a prerequisite for using local RAID;
- email settings store credentials in the OS keychain/credential vault, not in plaintext plists or registry values;
- any future telemetry is opt-in, content-minimized, separately documented, and off when the feature is absent.

### Privacy and secrets

An array's metadata may contain no user filenames or filesystem content. Diagnostics may contain device model/serial information, so report generation is a local, user-triggered action with a preview.

## Repository layout

Proposed initial layout:

```text
openraid/
├── Cargo.toml                 # workspace
├── crates/
│   ├── openraid-core/         # format, mapping, parity, state machines
│   ├── openraid-sim/          # deterministic simulator + fault injection
│   ├── openraid-ctl-proto/    # generated control API types
│   ├── openraid-daemon/       # user-space service
│   ├── openraid-ublk/         # Linux ublk block adapter + worker
│   └── openraid-cli/          # openraidctl
├── drivers/
│   ├── macos/OpenRAID.kext/   # IOKit/IOStorageFamily adapter
│   └── windows/OpenRAID/      # Storport miniport + service glue
├── apps/
│   ├── linux/OpenRAID/        # Linux desktop client (toolkit TBD)
│   ├── macos/OpenRAID/        # SwiftUI app
│   └── windows/OpenRAID/      # .NET app
├── packaging/
│   ├── linux/                 # systemd units, udev rules, .deb
│   ├── macos/                 # signed/notarized package scripts
│   └── windows/               # WiX/installer definition
├── proto/openraid/v1/         # local control schema
├── specs/                     # ODF, RAID semantics, test vectors
├── tests/
│   ├── conformance/
│   └── crash/
└── docs/
```

The directory names of platform drivers are illustrative. The enforced rule is that `specs/` and `crates/openraid-core/` have no dependency on an operating-system SDK.

## Decisions still open

These are intentionally not buried in the narrative above:

1. Exact ODF byte layout, stripe-unit constraints, metadata placement, and checksum choice.
2. Whether RAID 5/6 use a dedicated journal area, copy-on-write parity extents, or another write-hole prevention mechanism.
3. Logical and physical block-size policy for each host OS.
4. Whether a single array can expose multiple independent volumes in v1.0 or only after the first driver release.
5. In-place RAID-level conversion and online expansion scope. These are migration problems, not just arithmetic, and should follow a stable format and recovery engine.
6. Driver implementation language after the freestanding-core toolchain spike.
7. Final macOS installer/approval flow and supported OS floor.
8. Whether Windows ARM64 and cross-platform APFS/HFS+ support ever enter the product.
9. The final local IPC transport and authentication details per OS.
10. The project's name, after final name clearance.
11. Linux ublk library choice (`libublksrv` versus direct UAPI/io_uring), kernel floor, and whether ublk meets the performance and recovery bar.
12. Linux desktop UI toolkit and whether a Linux GUI is in v1.0 or follows the daemon/CLI.
13. Cross-OS filesystem guidance and whether OpenRAID ships any filesystem-specific integration beyond native OS tools.

## Definition of done for the architecture

The architecture is ready for implementation when:

- ODF v1 has an approved specification and at least two independent mental models of its recovery rules;
- the core test suite can generate and recover every supported RAID geometry from arbitrary single/double member loss;
- a no-op block device has been demonstrated on all three target platforms (Linux ublk plus the macOS and Windows driver spikes), or a documented platform fallback has been chosen;
- destructive operations have a plan/apply contract with preconditions and identity checks;
- the project has a contribution, license, and originality policy;
- the release signing and hardware-lab path is understood well enough to estimate the beta schedule.
