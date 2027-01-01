# OpenRAID plan, confirmation, and apply semantics

**Status:** Draft v1.0 — implemented by `openraid-plan` 0.1.0 for in-memory world state. It does not perform device I/O or define the control transport.

## Purpose

Every destructive or state-changing OpenRAID operation follows **plan -> review -> apply**. A plan is a deterministic, reviewable description of one mutation: which members are involved, their observed identity and state, the affected block ranges, warnings, and a digest. A confirmation binds the user's approval to that digest for a short time. Apply revalidates the plan against current state, rejects stale or tampered input, updates the modeled world, and records an audit entry.

The engine is pure and deterministic. Time is supplied by the caller as seconds so tests and adapters can reason about expiry without wall-clock dependence. Platform adapters execute approved operations against storage and persist the audit log; see [`docs/c-abi.md`](../docs/c-abi.md) for the current C boundary.

## World snapshot

`WorldSnapshot` contains:

- `arrays`: existing arrays, each with `array_uuid`, `Geometry`, `ArrayPhase`, `degraded_writes_enabled`, a persistent `protected` flag, a metadata `generation`, and `members` in physical member order;
- `unassigned_members`: observed members not currently belonging to an array;
- `revision`: a monotonic counter incremented by every applied mutation.

Each member snapshot records `member_uuid`, `device_fingerprint`, `member_blocks` (total ODF member blocks), `state` (`InSync`, `Rebuilding`, `Missing`, `Quarantined`, or `Stale`), and `generation`.

### State digest

`WorldSnapshot::digest()` is SHA-256 over a canonical encoding with domain separator `OPENRAID-STATE`, version byte `1`, revision, arrays sorted by `array_uuid` (members kept in physical order), each array's `protected` flag, and unassigned members sorted by `(member_uuid, device_fingerprint)`. Array order and unassigned-member order are therefore not significant, while member order within an array is significant because it affects mapping.

The revision is included so that an operation that does not change modeled structure or flags, such as erasing data blocks, still invalidates old plans after it is applied.

## Operations

Supported plan requests in v1:

| Request | Preconditions | Affected ranges | Warnings |
| --- | --- | --- | --- |
| `CreateArray { array_uuid, geometry, members }` | Non-zero array UUID not already present; member count equals `geometry.members()`; identities are non-zero and unique by UUID and fingerprint; every member is unassigned with state `InSync`; all member capacities are equal and at least 64 blocks with enough data area for one stripe unit | Two metadata ranges per member: blocks `0..16` and `N-16..N` (absolute member blocks) | `MetadataOnlyOperation`; `NoRedundancy` for non-RAID and RAID 0 |
| `DeleteArray { array_uuid }` | Array exists and its member count matches its geometry | Metadata ranges for members in state `InSync` only | `ArrayMetadataWillBeCleared`; `UnavailableMembersNotModified { count }` if any member is not in sync |
| `EraseVolume { array_uuid }` | Array exists, phase is `Clean`, and every member is `InSync`; member capacities are equal | One `DataArea` range per member: blocks `16..N-16` (absolute member blocks) | `DataAreaWillBeErased { blocks_per_member }` |
| `SetDegradedWrites { array_uuid, enabled }` | Array exists. Enabling requires phase `Degraded` or `Rebuilding` and the override currently off. Disabling requires the override currently on. | None | When enabling: `ExplicitDegradedWrites` and `DegradedArray`; none when disabling |
| `CertifyDevice { member }` / `ZeroDevice { member }` | Member is unassigned, present (`InSync`), has valid ODF capacity, and is not part of any array | Whole device: blocks `0..N` (absolute member blocks) | `DeviceDataWillBeOverwritten`, `NotSecureErase` |
| `QuickZeroDevice { member }` | Same as above | ODF metadata blocks `0..16` and `N-16..N` (absolute member blocks) | `OdfMetadataWillBeClearedByQuickZero`, `NotSecureErase` |
| `SetProtection { array_uuid, protected }` | Array exists; the requested value differs from the current flag (no-op changes are refused) | None | `ProtectionWillBeEnabled` or `ProtectionWillBeDisabled` |
| `RemoveMember { array_uuid, member }` | Array exists and is not protected; level is RAID 1; at least three members remain so the resulting geometry is valid; target is `InSync` or `Missing`; all other members are `InSync` | Metadata ranges on every remaining member, plus metadata ranges on the target when it is present (`InSync`) | `MemberWillBeRemoved`, `MirrorDepthReduced`, and `MemberMetadataWillBeCleared` when the target is present |

Plans include an observation for every involved member: identity, state, observed generation, and capacity. `capacity_blocks` is the logical usable capacity for `CreateArray` and `None` for other operations.

Adding a member, removing members from non-RAID1 levels, scheduling jobs, and formatting a filesystem are not part of this v1 operation set. They will be separate requests with their own precondition analysis and affected-range rules. Maintenance execution itself is defined in [`maintenance-jobs.md`](maintenance-jobs.md).

### Volume protection

An array with `protected = true` refuses `DeleteArray`, `EraseVolume`, and `RemoveMember` with `ArrayProtected`. Disabling protection requires an explicit `SetProtection { protected: false }` plan and a valid digest-bound confirmation; the unlock is recorded in the audit log. Future destructive operations and array variants must perform the same check. No-op protection changes are refused as `InvalidArrayState`.

Affected ranges use **absolute member-block coordinates** for this engine, matching ODF metadata and data-area boundaries. `AffectedArea` values are `Metadata`, `DataArea`, and `WholeDevice`. This is distinct from the data-area-relative mapping coordinates in [`raid-semantics.md`](raid-semantics.md).

## Plan digest and confirmation

`Plan::digest` is SHA-256 over a canonical encoding with domain separator `OPENRAID-PLAN`, version byte `1`, the operation fields, optional capacity, observations, affected ranges, warnings, and `state_digest`. `Plan::computed_digest()` recomputes it from current fields. The digest binds the entire reviewed plan, including the observed state snapshot.

`Plan::confirm(now, ttl_seconds)`:

- rejects `ttl_seconds == 0` or greater than `MAX_CONFIRMATION_TTL_SECONDS` (300 seconds) as `InvalidConfirmationLifetime`;
- rejects arithmetic overflow;
- returns `Confirmation { plan_digest, issued_at: now, expires_at: now + ttl_seconds }`.

The caller reviews the plan before calling `confirm`; the confirmation object contains only the digest and time bounds. It does not carry the plan itself.

## Apply

`apply_plan(plan, confirmation, world, now, actor, audit)` validates in this order:

1. `plan.digest == plan.computed_digest()`; otherwise `PlanTampered`.
2. `confirmation.plan_digest == plan.digest`; otherwise `ConfirmationDigestMismatch`.
3. Confirmation lifetime is positive and at most 300 seconds; otherwise `InvalidConfirmation`.
4. `now >= issued_at`; otherwise `ConfirmationNotYetValid`.
5. `now <= expires_at`; otherwise `ConfirmationExpired`.
6. Current `world.digest() == plan.state_digest`; otherwise `StaleState`.
7. The plan is regenerated from current world and its operation; any difference yields `PlanMismatch`. This catches forged plans whose digest and confirmation were both recomputed.
8. The mutation is applied to a clone of the world. On success, the revision is incremented, the world is replaced atomically, and one audit entry is appended.

Nothing is mutated on any failure. The expiry instant itself is valid. A plan/confirmation pair cannot be applied twice: after the first apply, the revision and therefore the world digest change, so replay is `StaleState`.

### Applying operations to the model

- **CreateArray:** unassigned member snapshots are removed from `unassigned_members`, reset to `InSync` with generation `1`, and placed in the new array in request order. The new array is `Clean`, generation `1`, with degraded writes disabled. Arrays are kept sorted by `array_uuid`.
- **DeleteArray:** the array is removed and its member snapshots move to `unassigned_members` with their states preserved, sorted by `(member_uuid, device_fingerprint)`.
- **EraseVolume:** data content is not modeled; the world structure is unchanged apart from the revision bump.
- **SetDegradedWrites:** the array's flag is set to the requested value.
- **CertifyDevice / ZeroDevice / QuickZeroDevice:** the target unassigned member's observed generation is reset to `0`; it remains unassigned and arrays are unchanged. The revision bump records the maintenance.
- **SetProtection:** the array's `protected` flag is set to the requested value.
- **RemoveMember:** only RAID 1 with sufficient remaining members is supported. The array's geometry is updated to the smaller member count, its generation increments, remaining members are set `InSync` with the new generation, and the array phase becomes `Clean`. A present target is moved to `unassigned_members` with generation `0`; a missing target is dropped from the model. Data-area blocks are not rewritten because every remaining mirror copy already holds the data.

## Audit log

`AuditLog` stores an append-only sequence of `AuditEntry` values. Each entry records:

- monotonic `sequence`, starting at 1;
- caller-supplied `timestamp` and `actor`;
- `plan_digest` and the resolved `operation`;
- `state_digest_before` and `state_digest_after`.

Every successful apply appends exactly one entry. The in-memory engine cannot prevent a daemon from losing the log on crash; the platform adapter must persist or forward entries to a durable audit sink before or with execution. Rejected apply attempts are not mutations and are not appended in v1; a daemon may log them separately.

## Error codes

`PlanError`: `EmptyArrayUuid`, `InvalidMemberIdentity`, `DuplicateMemberIdentity`, `ArrayAlreadyExists`, `ArrayNotFound`, `MemberNotAvailable`, `MemberCapacityTooSmall`, `UnequalMemberCapacity`, `GeometryMemberMismatch`, `Geometry(GeometryError)`, `InvalidArrayState`, `ArrayProtected`, `MemberRemovalUnsupported`, `ArithmeticOverflow`, `InvalidConfirmationLifetime`, `CorruptState`.

`ApplyError`: `PlanTampered`, `ConfirmationDigestMismatch`, `ConfirmationNotYetValid`, `ConfirmationExpired`, `InvalidConfirmation`, `StaleState`, `PlanError(PlanError)`, `PlanMismatch`, `AuditOverflow`.

## Security and safety properties

- Review and confirmation bind to the exact plan content and observed state, not just an operation name.
- A changed array, member state, generation, or revision makes an old plan stale.
- Tampering with a plan after confirmation fails digest verification; forging a plan with a recomputed digest still fails regeneration from current state.
- Confirmations are short-lived and single-use in practice because every apply bumps the revision.
- The audit entry ties actor and timestamp to plan digest and the before/after state digests.
- A protected volume cannot be deleted, erased, or have a member removed without a separately reviewed unlock plan and short-lived confirmation.
- The engine never claims that a plan was executed on storage; that is the adapter's responsibility.

## Limitations and future work

- No device I/O, control transport, authentication, or authorization is defined here. The control API must authenticate the actor and authorize the request.
- `WorldSnapshot` is modeled state, not a substitute for validating actual superblocks and member identities at execution time. Adapters must re-verify hardware identity and capacity before writing and must abort on any mismatch.
- Add/remove member, job scheduling, maintenance execution, filesystem formatting, and rebuild are separate operations.
- Member removal is limited to RAID 1 mirrors with enough remaining members; parity/other-level reshape removal is not implemented. The protection flag is part of the modeled world; the daemon must persist the world to make it durable across restart.
- Audit persistence, plan storage, and signed audit chains are daemon concerns.

## Conformance evidence

`crates/openraid-plan/tests/plan_apply.rs` covers plan content, metadata/data/whole-device ranges, capacities, warnings, confirmation TTL/expiry/binding, tampered and forged plans, stale state, replay rejection, create/delete/erase/degraded-write/maintenance/protection/member-removal validation and apply, audit sequencing, canonical world-digest behavior, and protected-flag persistence through world-state encode/decode. SHA-256 known vectors are tested in `crates/openraid-plan/src/sha256.rs`.

## World-state persistence

`WorldSnapshot::encode_state()` produces a versioned little-endian record with magic `OPENRAID-WORLD`, version byte `1`, revision, all arrays (including `degraded_writes_enabled` and `protected`), all member snapshots, unassigned members, and a trailing CRC32C. `WorldSnapshot::decode_state()` validates the checksum, magic, version, geometry, phase/state codes, lengths, and exact trailing position; any failure returns `CorruptState`. The codec is intended for the daemon's local state file so that protection and other world state survive restart; it is not an ODF on-disk format.

## Change log

| Version | Change |
| --- | --- |
| v1.0 | Initial plan/apply, confirmation, and audit semantics |
