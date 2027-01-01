# OpenRAID threat model and security review process

**Status:** initial software-only review completed on 2027-01-01 at `b169b08`; see the [security review record](security-review.md) for scope, method, findings, and disposition. Platform-layer review is still scheduled for the entry to the adapter phase and must be repeated before public beta and before the 1.0 release.

This document defines the assets, trust boundaries, threat actors, and review process for OpenRAID. It is a living checklist, not a claim that every mitigation is implemented. The table marks implemented, partial, and planned controls so that gaps stay visible.

## Assets

| Asset | Why it matters |
| --- | --- |
| User data on member disks | Irreplaceable data; corruption or loss is the primary harm |
| Array metadata and write-intent records | Incorrect metadata can mis-map a stripe, hide a member, or corrupt parity |
| Member identity and capacity facts | A wrong device treated as a member can be overwritten |
| Host integrity and privilege | Future daemon, adapters, and drivers run with elevated privilege |
| Signing keys, release credentials, and build pipelines | Compromise can distribute malicious builds |
| Notification credentials and diagnostics | May contain private addresses, serial numbers, or tokens |
| User trust and recovery path | Users must be able to understand and recover from a degraded array |

## Trust boundaries

1. **Disk bytes -> parser.** Any member block, journal record, or control message is untrusted input. The portable core and future parsers must validate sizes, versions, checksums, identities, and bounds before acting.
2. **Unprivileged client -> privileged service.** A future local daemon, socket, or named pipe is a privilege boundary. Peer credentials, permissions, and plan authorization must be checked on every mutating request.
3. **Portable core -> platform adapter.** The core has no OS access; the adapter must not bypass validation, allocate or block inside contexts that forbid it, or let panics unwind across the C ABI.
4. **Adapter -> kernel/OS storage stack.** The adapter handles untrusted SCSI/block requests, cancellation, flush ordering, and device removal without panicking or corrupting memory.
5. **Repository/CI -> released artifacts.** Pull requests, dependencies, workflows, signing keys, and release environments are all in the supply chain.

## Threat actors

- a user or administrator making a mistake (wrong disk, stale plan, degraded array);
- a local unprivileged user attempting to reach privileged operations;
- a failed, malicious, or substituted member device;
- malformed array metadata, a foreign signature, or adversarial disk contents;
- a network attacker (not exposed by default; relevant only to future update/notification integrations);
- a malicious or compromised dependency, contributor, workflow, or signing credential;
- a physical attacker or someone with existing kernel/administrator access (largely out of scope for v1, but documented).

## Threat register

| ID | Threat | Mitigation and evidence | Status |
| --- | --- | --- | --- |
| TM-01 | Malformed ODF metadata causes a panic, overflow, or unbounded read | 4096-byte length check, strict field validation, CRC32C, reserved-byte rejection; fuzz targets `odf_decode`/`odf_reseal`, deterministic mutation tests, Miri | Implemented in core; parser coverage expands with new formats |
| TM-02 | Stale, duplicate, or conflicting superblock copies select the wrong metadata | Generation and identity validation, copy selection, duplicate/misplaced-id and conflicting-identity rejection | Implemented in core |
| TM-03 | Stale, duplicate, or split-brain member is silently imported | Member availability rules, duplicate-arrival rejection, split-brain/evidence refusal, highest-generation selection, stale marking | Implemented in state machine; platform discovery/import not yet built |
| TM-04 | Wrong parity/reconstruction returns plausible but corrupt data | Independent oracle, conformance vectors, explicit over-limit errors, fail-closed recovery, property tests | Implemented in core; driver integration pending |
| TM-05 | Power loss leaves data and parity inconsistent | Ordered ODF publication, mirrored write-intent design, simulator crash/torn-write model | Partial: ODF ordering and simulator crash/torn-write tests implemented; journal codec and recovery driver pending |
| TM-06 | Degraded array permits write without informed consent | Read-only by default, explicit logged override, override cleared on failure | Implemented in state machine; UI/daemon policy pending |
| TM-07 | Destructive operation targets the wrong device or stale array | Stable identity, generation preconditions, no auto-format, fail-closed import, protected flag, digest-bound confirmations, explicit member-removal restrictions; macOS identity mapping uses IOKit/Disk Arbitration serial/WWN, capacity, and interface fingerprints, excludes transient BSD names and paths, and refuses duplicate identifiers | Implemented in the plan/apply layer and the read-only macOS identity package; platform device binding and the storage adapter are pending |
| TM-08 | Unprivileged local user reaches privileged service | Unix socket mode 0600 with peer-UID authentication; Windows named pipe user-only DACL with peer-user SID check; no TCP/UDP listener by default | Implemented for the Unix control daemon and both transports; the privileged storage service and Windows named-pipe daemon host are pending (SR-03/SR-04 fixed) |
| TM-09 | Untrusted control messages or plans bypass validation | Versioned schema with unknown-field rejection, frame-size cap, plan digests/expiry/confirmations, tamper/stale/replay tests, `control_inputs` and `control_protocol` fuzz targets | Implemented for the v1 job surface and plan/apply; non-job methods pending |
| TM-10 | Large or hostile ranges cause memory or CPU exhaustion | Caller-bounded ranges in core; fuzz harness bounds input; 1 MiB control frame cap; serde recursion limits; service job/event quotas and paginated event responses; daemon connection cap, idle deadline, and per-request read/write deadlines | Implemented for the in-memory service and Unix control daemon; storage-adapter bounds remain with the adapters |
| TM-11 | Secrets, serial numbers, or user data leak through logs/diagnostics/CI | Support-report redaction, no telemetry, content-hygiene gate, secret handling in protected environments, sanitized/bounded daemon log text with no request bodies or member identifiers, identity output containing serials documented as sensitive and sent nowhere | Implemented for current surfaces; platform-adapter, installer, and future audit logging remain to be reviewed |
| TM-12 | Compromised dependency or build tool injects code | `deny.toml`, locked dependencies, CI source checks, minimal dependency policy, CycloneDX SBOM, checksum manifests, release-metadata artifact | Partial: dependency policy and metadata tooling implemented; signing and provenance attestations not active |
| TM-13 | Malicious PR or binary/private data enters the repo or release | Content-hygiene gate, DCO, templates, review, future CODEOWNERS/protected branches, no PR access to signing secrets | Partial; branch protection and release environment are maintainer settings |
| TM-14 | Signing key or release credential is exposed | Protected release environment, least-privilege permissions, no PR access, rotation/revocation procedure | Design documented; not yet configured |
| TM-15 | Driver or adapter panic/unwind or memory unsafety | `forbid(unsafe_code)` core, null/alignment/length checks at the C ABI, no unwinding across the C ABI, C smoke test with ASan/UBSan, adapter design reviews | Core and C ABI implemented and tested; platform adapters not yet built |
| TM-16 | Foreign metadata is silently claimed or overwritten | No auto-format; foreign signatures refused; explicit import/selection | Design and core refusal rules; platform implementation pending |
| TM-17 | Update/notification path leaks credentials or runs untrusted code | No auto-update or email in v1; future signed update feeds and OS credential vaults | Planned for later phases |
| TM-18 | Malicious lab firmware or a compromised test host invalidates test evidence | Dedicated disposable lanes, independent checksums, lab register, private serial records, no primary-system writes | Process and templates documented; lane setup pending |
| TM-19 | A local endpoint is spoofed or hijacked before the service starts | Unix `bind_private`/`ensure_private_socket_directory` require a real 0700 directory owned by the service user and `UnixClient::connect` verifies a current-user-owned 0600 socket; `openraidd` refuses to replace a live socket and removes its socket on shutdown; Windows pipe uses a user-only DACL plus `FILE_FLAG_FIRST_PIPE_INSTANCE`; peer checks authenticate the client to the server | Implemented for the Unix control daemon and both transports; Windows named-pipe daemon host integration pending (SR-03 fixed) |

## Security review triggers

Repeat or extend this review when any of the following happens:

- a new on-disk, journal, or control-format parser is added;
- the privileged daemon, socket/named pipe, or any privilege boundary is implemented;
- a platform adapter or driver begins handling real or virtual block devices;
- a signing, update, telemetry, or notification feature is introduced;
- a new dependency class or build-time code execution is introduced;
- a critical/high finding is fixed, or before a beta or 1.0 release.

## Review process

1. **Owner:** the maintainer schedules and records the review; reviewers should include someone familiar with the platform and someone focused on storage correctness.
2. **Inputs:** this document, [`SECURITY.md`](../SECURITY.md), architecture and specifications, the test plan, and the current CI/release configuration.
3. **Method:** walk the trust boundaries and threat register; for each threat confirm a control and its evidence, or record an accepted risk or open finding.
4. **Output:** update the register status and create GitHub issues labelled `area/security` for findings. Active vulnerabilities stay in private advisories until disclosure.
5. **Tracking:** issue #84 tracks the complete threat model and security review. Completed reviews are recorded in [`security-review.md`](security-review.md) or a dated successor; the initial software-only review was recorded on 2027-01-01, and the platform-layer review is the next gate noted at the top of this document.
6. **Cadence:** at every phase gate, before any write-capable platform adapter ships, before public beta, and before 1.0. A material design change may require an out-of-cycle review.

## Initial review checklist

- [x] Every implemented trust boundary has a named owner and a validation strategy; platform boundaries are revisited when those components land.
- [x] Every implemented parser has a fuzz target and malformed-input regression tests.
- [x] Every destructive operation in the plan/apply layer has identity preconditions and a fail-closed path; platform device binding is still pending.
- [ ] Every crash/fault interleaving required by the write-intent design has a simulator test or is explicitly open.
- [x] Implemented privilege boundaries use least privilege and check peer identity; Unix control daemon lifecycle hardening (accept loop, limits, timeouts, private socket directory, sanitized logging) is implemented and tested.
- [x] CI and release tooling keep secrets out of pull-request jobs and repository content; no signing credential is configured.
- [ ] Release artifacts are built from locked sources, signed in a protected environment, and verified before publication.
- [x] Open findings have a severity, an owner, and a tracking issue or advisory.

## Out of scope

The following are excluded from the v1 threat model unless a future feature changes the boundary: physical theft, cold-boot attacks, malicious firmware, compromise of the host OS or kernel, side-channel attacks, and data recovery from non-OpenRAID formats. The operating system's filesystems and third-party tools are covered by their own security processes.
