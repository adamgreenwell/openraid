//! Deterministic plan/apply engine for OpenRAID.
//!
//! The engine works on an in-memory world snapshot. It validates a requested
//! mutation, produces a canonical plan with affected ranges and warnings,
//! computes a SHA-256 digest over that plan, binds a short-lived confirmation
//! to the digest, rejects stale state at apply time, and appends an audit entry
//! for every applied mutation. It performs no device I/O; platform adapters
//! execute the approved plan against storage.

#![no_std]

extern crate alloc;

mod sha256;

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use openraid_core::{ArrayPhase, Geometry, GeometryError, MemberState, RaidLevel, crc32c};
use sha256::sha256;

pub type Uuid = [u8; 16];
pub type Fingerprint = [u8; 32];

/// ODF v1 reserved blocks at the start and end of every member.
pub const ODF_RESERVED_BLOCKS: u64 = 16;
/// ODF v1 minimum total member size.
pub const ODF_MIN_MEMBER_BLOCKS: u64 = 64;
/// Maximum lifetime of a confirmation, in seconds.
pub const MAX_CONFIRMATION_TTL_SECONDS: u64 = 300;

const STATE_DIGEST_DOMAIN: &[u8] = b"OPENRAID-STATE";
const PLAN_DIGEST_DOMAIN: &[u8] = b"OPENRAID-PLAN";
const DIGEST_VERSION: u8 = 1;

struct Encoder {
    bytes: Vec<u8>,
}

impl Encoder {
    fn new() -> Self {
        Self { bytes: Vec::new() }
    }

    fn u8(&mut self, value: u8) {
        self.bytes.push(value);
    }

    fn bool(&mut self, value: bool) {
        self.u8(u8::from(value));
    }

    fn u16(&mut self, value: u16) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    fn u32(&mut self, value: u32) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    fn u64(&mut self, value: u64) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    fn bytes(&mut self, value: &[u8]) {
        self.bytes.extend_from_slice(value);
    }

    fn identity(&mut self, identity: &MemberIdentity) {
        self.bytes(&identity.member_uuid);
        self.bytes(&identity.device_fingerprint);
    }

    fn geometry(&mut self, geometry: &Geometry) {
        self.u8(geometry.level().code());
        self.u16(geometry.members());
        self.u32(geometry.stripe_blocks());
    }
}

fn phase_code(phase: ArrayPhase) -> u8 {
    match phase {
        ArrayPhase::Importing => 0,
        ArrayPhase::Clean => 1,
        ArrayPhase::Degraded => 2,
        ArrayPhase::Rebuilding => 3,
        ArrayPhase::Failed => 4,
    }
}

fn phase_from_code(code: u8) -> Option<ArrayPhase> {
    match code {
        0 => Some(ArrayPhase::Importing),
        1 => Some(ArrayPhase::Clean),
        2 => Some(ArrayPhase::Degraded),
        3 => Some(ArrayPhase::Rebuilding),
        4 => Some(ArrayPhase::Failed),
        _ => None,
    }
}

fn member_state_code(state: MemberState) -> u8 {
    match state {
        MemberState::InSync => 0,
        MemberState::Rebuilding => 1,
        MemberState::Missing => 2,
        MemberState::Quarantined => 3,
        MemberState::Stale => 4,
    }
}

fn member_state_from_code(code: u8) -> Option<MemberState> {
    match code {
        0 => Some(MemberState::InSync),
        1 => Some(MemberState::Rebuilding),
        2 => Some(MemberState::Missing),
        3 => Some(MemberState::Quarantined),
        4 => Some(MemberState::Stale),
        _ => None,
    }
}

fn read_u8(bytes: &[u8], cursor: &mut usize) -> Result<u8, PlanError> {
    let value = *bytes.get(*cursor).ok_or(PlanError::CorruptState)?;
    *cursor += 1;
    Ok(value)
}

fn read_u16(bytes: &[u8], cursor: &mut usize) -> Result<u16, PlanError> {
    let mut raw = [0u8; 2];
    let end = cursor.checked_add(2).ok_or(PlanError::CorruptState)?;
    raw.copy_from_slice(bytes.get(*cursor..end).ok_or(PlanError::CorruptState)?);
    *cursor = end;
    Ok(u16::from_le_bytes(raw))
}

fn read_u32(bytes: &[u8], cursor: &mut usize) -> Result<u32, PlanError> {
    let mut raw = [0u8; 4];
    let end = cursor.checked_add(4).ok_or(PlanError::CorruptState)?;
    raw.copy_from_slice(bytes.get(*cursor..end).ok_or(PlanError::CorruptState)?);
    *cursor = end;
    Ok(u32::from_le_bytes(raw))
}

fn read_u64(bytes: &[u8], cursor: &mut usize) -> Result<u64, PlanError> {
    let mut raw = [0u8; 8];
    let end = cursor.checked_add(8).ok_or(PlanError::CorruptState)?;
    raw.copy_from_slice(bytes.get(*cursor..end).ok_or(PlanError::CorruptState)?);
    *cursor = end;
    Ok(u64::from_le_bytes(raw))
}

fn read_fixed<const N: usize>(bytes: &[u8], cursor: &mut usize) -> Result<[u8; N], PlanError> {
    let end = cursor.checked_add(N).ok_or(PlanError::CorruptState)?;
    let slice = bytes.get(*cursor..end).ok_or(PlanError::CorruptState)?;
    let mut value = [0u8; N];
    value.copy_from_slice(slice);
    *cursor = end;
    Ok(value)
}

fn read_member_snapshot(bytes: &[u8], cursor: &mut usize) -> Result<MemberSnapshot, PlanError> {
    let member_uuid = read_fixed::<16>(bytes, cursor)?;
    let device_fingerprint = read_fixed::<32>(bytes, cursor)?;
    let member_blocks = read_u64(bytes, cursor)?;
    let state = member_state_from_code(read_u8(bytes, cursor)?).ok_or(PlanError::CorruptState)?;
    let generation = read_u64(bytes, cursor)?;
    Ok(MemberSnapshot {
        member_uuid,
        device_fingerprint,
        member_blocks,
        state,
        generation,
    })
}

/// Stable identity of one member.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemberIdentity {
    pub member_uuid: Uuid,
    pub device_fingerprint: Fingerprint,
}

impl MemberIdentity {
    pub const fn new(member_uuid: Uuid, device_fingerprint: Fingerprint) -> Self {
        Self {
            member_uuid,
            device_fingerprint,
        }
    }

    fn is_valid(&self) -> bool {
        self.member_uuid.iter().any(|byte| *byte != 0)
            && self.device_fingerprint.iter().any(|byte| *byte != 0)
    }
}

/// Observed member as supplied to the planner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberSnapshot {
    pub member_uuid: Uuid,
    pub device_fingerprint: Fingerprint,
    pub member_blocks: u64,
    pub state: MemberState,
    pub generation: u64,
}

impl MemberSnapshot {
    fn identity(&self) -> MemberIdentity {
        MemberIdentity::new(self.member_uuid, self.device_fingerprint)
    }
}

/// Observed array as supplied to the planner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArraySnapshot {
    pub array_uuid: Uuid,
    pub geometry: Geometry,
    pub phase: ArrayPhase,
    pub degraded_writes_enabled: bool,
    /// When true, destructive array operations require an explicit
    /// unprotect plan/apply approval first.
    pub protected: bool,
    pub generation: u64,
    /// Members in physical member order; this order is part of mapping.
    pub members: Vec<MemberSnapshot>,
}

/// Complete observed world for one planning operation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorldSnapshot {
    pub arrays: Vec<ArraySnapshot>,
    pub unassigned_members: Vec<MemberSnapshot>,
    /// Monotonic revision included in the state digest so every applied
    /// mutation invalidates old plans even when the modeled content is
    /// otherwise unchanged (for example an erase of data blocks).
    pub revision: u64,
}

impl WorldSnapshot {
    /// Canonical SHA-256 digest of this world snapshot.
    pub fn digest(&self) -> [u8; 32] {
        let mut encoder = Encoder::new();
        encoder.bytes(STATE_DIGEST_DOMAIN);
        encoder.u8(DIGEST_VERSION);
        encoder.u64(self.revision);

        let mut arrays: Vec<&ArraySnapshot> = self.arrays.iter().collect();
        arrays.sort_by_key(|left| left.array_uuid);
        encoder.u32(u32::try_from(arrays.len()).unwrap_or(u32::MAX));
        for array in arrays {
            encoder.bytes(&array.array_uuid);
            encoder.geometry(&array.geometry);
            encoder.u8(phase_code(array.phase));
            encoder.bool(array.degraded_writes_enabled);
            encoder.bool(array.protected);
            encoder.u64(array.generation);
            encoder.u32(u32::try_from(array.members.len()).unwrap_or(u32::MAX));
            for member in &array.members {
                encoder.bytes(&member.member_uuid);
                encoder.bytes(&member.device_fingerprint);
                encoder.u64(member.member_blocks);
                encoder.u8(member_state_code(member.state));
                encoder.u64(member.generation);
            }
        }

        let mut unassigned: Vec<&MemberSnapshot> = self.unassigned_members.iter().collect();
        unassigned.sort_by(|left, right| {
            (left.member_uuid, left.device_fingerprint)
                .cmp(&(right.member_uuid, right.device_fingerprint))
        });
        encoder.u32(u32::try_from(unassigned.len()).unwrap_or(u32::MAX));
        for member in unassigned {
            encoder.bytes(&member.member_uuid);
            encoder.bytes(&member.device_fingerprint);
            encoder.u64(member.member_blocks);
            encoder.u8(member_state_code(member.state));
            encoder.u64(member.generation);
        }
        sha256(&encoder.bytes)
    }

    /// Serialize the complete world snapshot, including array protection,
    /// for persistent daemon storage. The encoding is versioned and protected
    /// by a trailing CRC32C.
    pub fn encode_state(&self) -> Vec<u8> {
        let mut encoder = Encoder::new();
        encoder.bytes(b"OPENRAID-WORLD");
        encoder.u8(1);
        encoder.u64(self.revision);
        let mut arrays: Vec<&ArraySnapshot> = self.arrays.iter().collect();
        arrays.sort_by_key(|left| left.array_uuid);
        encoder.u32(u32::try_from(arrays.len()).unwrap_or(u32::MAX));
        for array in arrays {
            encoder.bytes(&array.array_uuid);
            encoder.geometry(&array.geometry);
            encoder.u8(phase_code(array.phase));
            encoder.bool(array.degraded_writes_enabled);
            encoder.bool(array.protected);
            encoder.u64(array.generation);
            encoder.u32(u32::try_from(array.members.len()).unwrap_or(u32::MAX));
            for member in &array.members {
                encoder.bytes(&member.member_uuid);
                encoder.bytes(&member.device_fingerprint);
                encoder.u64(member.member_blocks);
                encoder.u8(member_state_code(member.state));
                encoder.u64(member.generation);
            }
        }
        let mut unassigned: Vec<&MemberSnapshot> = self.unassigned_members.iter().collect();
        unassigned.sort_by(|left, right| {
            (left.member_uuid, left.device_fingerprint)
                .cmp(&(right.member_uuid, right.device_fingerprint))
        });
        encoder.u32(u32::try_from(unassigned.len()).unwrap_or(u32::MAX));
        for member in unassigned {
            encoder.bytes(&member.member_uuid);
            encoder.bytes(&member.device_fingerprint);
            encoder.u64(member.member_blocks);
            encoder.u8(member_state_code(member.state));
            encoder.u64(member.generation);
        }
        let checksum = crc32c(&encoder.bytes);
        encoder.u32(checksum);
        encoder.bytes
    }

    /// Decode a world snapshot produced by [`Self::encode_state`].
    pub fn decode_state(bytes: &[u8]) -> Result<Self, PlanError> {
        let payload_end = bytes.len().checked_sub(4).ok_or(PlanError::CorruptState)?;
        let mut checksum_raw = [0u8; 4];
        checksum_raw.copy_from_slice(&bytes[payload_end..]);
        if u32::from_le_bytes(checksum_raw) != crc32c(&bytes[..payload_end]) {
            return Err(PlanError::CorruptState);
        }
        let mut cursor = 0usize;
        if read_fixed::<14>(bytes, &mut cursor)? != *b"OPENRAID-WORLD" {
            return Err(PlanError::CorruptState);
        }
        if read_u8(bytes, &mut cursor)? != 1 {
            return Err(PlanError::CorruptState);
        }
        let revision = read_u64(bytes, &mut cursor)?;
        let array_count = read_u32(bytes, &mut cursor)? as usize;
        if array_count > bytes.len() {
            return Err(PlanError::CorruptState);
        }
        let mut arrays = Vec::with_capacity(array_count);
        for _ in 0..array_count {
            let array_uuid = read_fixed::<16>(bytes, &mut cursor)?;
            let level = read_u8(bytes, &mut cursor)?;
            let members = read_u16(bytes, &mut cursor)?;
            let stripe_blocks = read_u32(bytes, &mut cursor)?;
            let level = RaidLevel::from_code(level).ok_or(PlanError::CorruptState)?;
            let geometry = Geometry::new(level, members, stripe_blocks)
                .map_err(|_| PlanError::CorruptState)?;
            let phase =
                phase_from_code(read_u8(bytes, &mut cursor)?).ok_or(PlanError::CorruptState)?;
            let degraded_writes_enabled = match read_u8(bytes, &mut cursor)? {
                0 => false,
                1 => true,
                _ => return Err(PlanError::CorruptState),
            };
            let protected = match read_u8(bytes, &mut cursor)? {
                0 => false,
                1 => true,
                _ => return Err(PlanError::CorruptState),
            };
            let generation = read_u64(bytes, &mut cursor)?;
            let member_count = read_u32(bytes, &mut cursor)? as usize;
            if member_count > bytes.len() {
                return Err(PlanError::CorruptState);
            }
            let mut array_members = Vec::with_capacity(member_count);
            for _ in 0..member_count {
                array_members.push(read_member_snapshot(bytes, &mut cursor)?);
            }
            arrays.push(ArraySnapshot {
                array_uuid,
                geometry,
                phase,
                degraded_writes_enabled,
                protected,
                generation,
                members: array_members,
            });
        }
        let unassigned_count = read_u32(bytes, &mut cursor)? as usize;
        if unassigned_count > bytes.len() {
            return Err(PlanError::CorruptState);
        }
        let mut unassigned_members = Vec::with_capacity(unassigned_count);
        for _ in 0..unassigned_count {
            unassigned_members.push(read_member_snapshot(bytes, &mut cursor)?);
        }
        if cursor != payload_end {
            return Err(PlanError::CorruptState);
        }
        Ok(Self {
            arrays,
            unassigned_members,
            revision,
        })
    }
}

/// Requested mutation before validation and resolution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanRequest {
    CreateArray {
        array_uuid: Uuid,
        geometry: Geometry,
        members: Vec<MemberIdentity>,
    },
    DeleteArray {
        array_uuid: Uuid,
    },
    EraseVolume {
        array_uuid: Uuid,
    },
    SetDegradedWrites {
        array_uuid: Uuid,
        enabled: bool,
    },
    CertifyDevice {
        member: MemberIdentity,
    },
    ZeroDevice {
        member: MemberIdentity,
    },
    QuickZeroDevice {
        member: MemberIdentity,
    },
    SetProtection {
        array_uuid: Uuid,
        protected: bool,
    },
    RemoveMember {
        array_uuid: Uuid,
        member: MemberIdentity,
    },
}

/// Resolved mutation stored in a plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanOperation {
    CreateArray {
        array_uuid: Uuid,
        geometry: Geometry,
        member_identities: Vec<MemberIdentity>,
    },
    DeleteArray {
        array_uuid: Uuid,
    },
    EraseVolume {
        array_uuid: Uuid,
    },
    SetDegradedWrites {
        array_uuid: Uuid,
        enabled: bool,
    },
    CertifyDevice {
        member: MemberIdentity,
    },
    ZeroDevice {
        member: MemberIdentity,
    },
    QuickZeroDevice {
        member: MemberIdentity,
    },
    SetProtection {
        array_uuid: Uuid,
        protected: bool,
    },
    RemoveMember {
        array_uuid: Uuid,
        member: MemberIdentity,
    },
}

/// Area of a member affected by a plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AffectedArea {
    /// Reserved metadata blocks in absolute member-block coordinates.
    Metadata,
    /// Data area blocks in absolute member-block coordinates (16..N-16).
    DataArea,
    /// Every block of the member device (0..N).
    WholeDevice,
}

/// One contiguous affected block range on a member.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AffectedRange {
    pub member_uuid: Uuid,
    pub area: AffectedArea,
    pub start_block: u64,
    pub block_count: u64,
}

/// Warning attached to a plan for review.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanWarning {
    /// Create writes only ODF metadata; filesystem creation is separate.
    MetadataOnlyOperation,
    /// Delete clears array metadata; data blocks are not promised to be erased.
    ArrayMetadataWillBeCleared,
    /// Erase overwrites the data area.
    DataAreaWillBeErased { blocks_per_member: u64 },
    /// The chosen level has no redundancy.
    NoRedundancy,
    /// The array is currently degraded or rebuilding.
    DegradedArray,
    /// Degraded writes are being enabled explicitly.
    ExplicitDegradedWrites,
    /// Some array members were not in sync and are not modified by this plan.
    UnavailableMembersNotModified { count: u32 },
    /// The whole device data area and metadata will be overwritten.
    DeviceDataWillBeOverwritten,
    /// Quick-zero clears ODF metadata but leaves the data area untouched.
    OdfMetadataWillBeClearedByQuickZero,
    /// The operation is not a secure erase.
    NotSecureErase,
    /// The volume protection flag will be enabled.
    ProtectionWillBeEnabled,
    /// The volume protection flag will be disabled (explicit unlock).
    ProtectionWillBeDisabled,
    /// The listed member will be removed from the array.
    MemberWillBeRemoved,
    /// A RAID 1 array will have fewer mirror copies after removal.
    MirrorDepthReduced,
    /// The removed member's ODF metadata will be cleared.
    MemberMetadataWillBeCleared,
}

/// Observed state of a member included in the plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemberObservation {
    pub identity: MemberIdentity,
    pub state: MemberState,
    pub generation: u64,
    pub member_blocks: u64,
}

/// Canonical, reviewable plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub operation: PlanOperation,
    pub observations: Vec<MemberObservation>,
    pub affected_ranges: Vec<AffectedRange>,
    pub warnings: Vec<PlanWarning>,
    pub capacity_blocks: Option<u64>,
    pub state_digest: [u8; 32],
    pub digest: [u8; 32],
}

impl Plan {
    /// Validate a request against the observed world and produce a plan.
    pub fn generate(request: &PlanRequest, world: &WorldSnapshot) -> Result<Self, PlanError> {
        create_plan(request, world)
    }

    /// Recompute the plan digest from its current fields.
    pub fn computed_digest(&self) -> [u8; 32] {
        compute_plan_digest(self)
    }

    /// Issue a confirmation bound to this plan's digest and a short expiry.
    pub fn confirm(&self, now: u64, ttl_seconds: u64) -> Result<Confirmation, PlanError> {
        if ttl_seconds == 0 || ttl_seconds > MAX_CONFIRMATION_TTL_SECONDS {
            return Err(PlanError::InvalidConfirmationLifetime);
        }
        let expires_at = now
            .checked_add(ttl_seconds)
            .ok_or(PlanError::ArithmeticOverflow)?;
        Ok(Confirmation {
            plan_digest: self.digest,
            issued_at: now,
            expires_at,
        })
    }
}

/// Errors while generating a plan or issuing a confirmation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanError {
    EmptyArrayUuid,
    InvalidMemberIdentity,
    DuplicateMemberIdentity,
    ArrayAlreadyExists,
    ArrayNotFound,
    MemberNotAvailable,
    MemberCapacityTooSmall,
    UnequalMemberCapacity,
    GeometryMemberMismatch,
    Geometry(GeometryError),
    InvalidArrayState,
    ArrayProtected,
    MemberRemovalUnsupported,
    ArithmeticOverflow,
    InvalidConfirmationLifetime,
    CorruptState,
}

/// Short-lived confirmation bound to one plan digest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Confirmation {
    pub plan_digest: [u8; 32],
    pub issued_at: u64,
    pub expires_at: u64,
}

/// One applied mutation in the audit log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditEntry {
    pub sequence: u64,
    pub timestamp: u64,
    pub actor: String,
    pub plan_digest: [u8; 32],
    pub operation: PlanOperation,
    pub state_digest_before: [u8; 32],
    pub state_digest_after: [u8; 32],
}

/// Append-only in-memory audit log. A daemon adapter must persist or forward
/// these entries to its durable audit sink.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditLog {
    entries: Vec<AuditEntry>,
    next_sequence: u64,
}

impl AuditLog {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            next_sequence: 1,
        }
    }

    pub fn entries(&self) -> &[AuditEntry] {
        &self.entries
    }
}

impl Default for AuditLog {
    fn default() -> Self {
        Self::new()
    }
}

/// Errors returned when applying a plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplyError {
    PlanTampered,
    ConfirmationDigestMismatch,
    ConfirmationNotYetValid,
    ConfirmationExpired,
    InvalidConfirmation,
    StaleState,
    PlanError(PlanError),
    PlanMismatch,
    AuditOverflow,
}

fn data_blocks(member_blocks: u64) -> Result<u64, PlanError> {
    if member_blocks < ODF_MIN_MEMBER_BLOCKS {
        return Err(PlanError::MemberCapacityTooSmall);
    }
    member_blocks
        .checked_sub(ODF_RESERVED_BLOCKS * 2)
        .ok_or(PlanError::MemberCapacityTooSmall)
}

fn usable_capacity(geometry: &Geometry, member_blocks: u64) -> Result<u64, PlanError> {
    let data = data_blocks(member_blocks)?;
    if data < u64::from(geometry.stripe_blocks()) {
        return Err(PlanError::MemberCapacityTooSmall);
    }
    geometry.usable_blocks(data).map_err(PlanError::Geometry)
}

fn metadata_ranges(
    identity: &MemberIdentity,
    member_blocks: u64,
) -> Result<Vec<AffectedRange>, PlanError> {
    data_blocks(member_blocks)?;
    let tail_start = member_blocks - ODF_RESERVED_BLOCKS;
    Ok(vec![
        AffectedRange {
            member_uuid: identity.member_uuid,
            area: AffectedArea::Metadata,
            start_block: 0,
            block_count: ODF_RESERVED_BLOCKS,
        },
        AffectedRange {
            member_uuid: identity.member_uuid,
            area: AffectedArea::Metadata,
            start_block: tail_start,
            block_count: ODF_RESERVED_BLOCKS,
        },
    ])
}

fn find_array<'a>(world: &'a WorldSnapshot, array_uuid: &Uuid) -> Option<&'a ArraySnapshot> {
    world
        .arrays
        .iter()
        .find(|array| &array.array_uuid == array_uuid)
}

fn validate_array_shape(array: &ArraySnapshot) -> Result<(), PlanError> {
    if array.members.len() != usize::from(array.geometry.members()) {
        return Err(PlanError::InvalidArrayState);
    }
    for member in &array.members {
        data_blocks(member.member_blocks)?;
    }
    Ok(())
}

fn maintenance_member<'a>(
    world: &'a WorldSnapshot,
    identity: &MemberIdentity,
) -> Result<&'a MemberSnapshot, PlanError> {
    if !identity.is_valid() {
        return Err(PlanError::InvalidMemberIdentity);
    }
    if world.arrays.iter().any(|array| {
        array.members.iter().any(|member| {
            member.member_uuid == identity.member_uuid
                || member.device_fingerprint == identity.device_fingerprint
        })
    }) {
        return Err(PlanError::MemberNotAvailable);
    }
    let member = world
        .unassigned_members
        .iter()
        .find(|member| member.identity() == *identity)
        .ok_or(PlanError::MemberNotAvailable)?;
    if member.state != MemberState::InSync {
        return Err(PlanError::MemberNotAvailable);
    }
    data_blocks(member.member_blocks)?;
    Ok(member)
}

fn observations(array: &ArraySnapshot) -> Vec<MemberObservation> {
    array
        .members
        .iter()
        .map(|member| MemberObservation {
            identity: member.identity(),
            state: member.state,
            generation: member.generation,
            member_blocks: member.member_blocks,
        })
        .collect()
}

fn create_plan(request: &PlanRequest, world: &WorldSnapshot) -> Result<Plan, PlanError> {
    let state_digest = world.digest();
    let (operation, observations, affected_ranges, warnings, capacity_blocks) = match request {
        PlanRequest::CreateArray {
            array_uuid,
            geometry,
            members,
        } => {
            if *array_uuid == [0u8; 16] {
                return Err(PlanError::EmptyArrayUuid);
            }
            if find_array(world, array_uuid).is_some() {
                return Err(PlanError::ArrayAlreadyExists);
            }
            if members.len() != usize::from(geometry.members()) {
                return Err(PlanError::GeometryMemberMismatch);
            }
            for (index, identity) in members.iter().enumerate() {
                if !identity.is_valid() {
                    return Err(PlanError::InvalidMemberIdentity);
                }
                for other in &members[..index] {
                    if other.member_uuid == identity.member_uuid
                        || other.device_fingerprint == identity.device_fingerprint
                    {
                        return Err(PlanError::DuplicateMemberIdentity);
                    }
                }
            }
            if world.arrays.iter().any(|array| {
                array.members.iter().any(|member| {
                    members.iter().any(|identity| {
                        identity.member_uuid == member.member_uuid
                            || identity.device_fingerprint == member.device_fingerprint
                    })
                })
            }) {
                return Err(PlanError::MemberNotAvailable);
            }

            let mut observations = Vec::with_capacity(members.len());
            let mut ranges = Vec::new();
            let mut capacity: Option<u64> = None;
            for identity in members {
                let member = world
                    .unassigned_members
                    .iter()
                    .find(|member| member.identity() == *identity)
                    .ok_or(PlanError::MemberNotAvailable)?;
                if member.state != MemberState::InSync {
                    return Err(PlanError::MemberNotAvailable);
                }
                match capacity {
                    None => capacity = Some(member.member_blocks),
                    Some(blocks) if blocks != member.member_blocks => {
                        return Err(PlanError::UnequalMemberCapacity);
                    }
                    Some(_) => {}
                }
                ranges.extend(metadata_ranges(identity, member.member_blocks)?);
                observations.push(MemberObservation {
                    identity: *identity,
                    state: member.state,
                    generation: member.generation,
                    member_blocks: member.member_blocks,
                });
            }
            let member_blocks = capacity.ok_or(PlanError::GeometryMemberMismatch)?;
            let usable = usable_capacity(geometry, member_blocks)?;
            let mut warnings = vec![PlanWarning::MetadataOnlyOperation];
            if matches!(
                geometry.level(),
                openraid_core::RaidLevel::NonRaid | openraid_core::RaidLevel::Raid0
            ) {
                warnings.push(PlanWarning::NoRedundancy);
            }
            (
                PlanOperation::CreateArray {
                    array_uuid: *array_uuid,
                    geometry: *geometry,
                    member_identities: members.clone(),
                },
                observations,
                ranges,
                warnings,
                Some(usable),
            )
        }
        PlanRequest::DeleteArray { array_uuid } => {
            let array = find_array(world, array_uuid).ok_or(PlanError::ArrayNotFound)?;
            if array.protected {
                return Err(PlanError::ArrayProtected);
            }
            validate_array_shape(array)?;
            let mut observations = Vec::new();
            let mut ranges = Vec::new();
            let mut unavailable = 0u32;
            for member in &array.members {
                observations.push(MemberObservation {
                    identity: member.identity(),
                    state: member.state,
                    generation: member.generation,
                    member_blocks: member.member_blocks,
                });
                if member.state == MemberState::InSync {
                    ranges.extend(metadata_ranges(&member.identity(), member.member_blocks)?);
                } else {
                    unavailable = unavailable.saturating_add(1);
                }
            }
            let mut warnings = vec![PlanWarning::ArrayMetadataWillBeCleared];
            if unavailable > 0 {
                warnings.push(PlanWarning::UnavailableMembersNotModified { count: unavailable });
            }
            (
                PlanOperation::DeleteArray {
                    array_uuid: *array_uuid,
                },
                observations,
                ranges,
                warnings,
                None,
            )
        }
        PlanRequest::EraseVolume { array_uuid } => {
            let array = find_array(world, array_uuid).ok_or(PlanError::ArrayNotFound)?;
            if array.protected {
                return Err(PlanError::ArrayProtected);
            }
            validate_array_shape(array)?;
            if array.phase != ArrayPhase::Clean
                || array
                    .members
                    .iter()
                    .any(|member| member.state != MemberState::InSync)
            {
                return Err(PlanError::InvalidArrayState);
            }
            let first_blocks = array.members[0].member_blocks;
            let blocks_per_member = data_blocks(first_blocks)?;
            let mut ranges = Vec::with_capacity(array.members.len());
            for member in &array.members {
                if member.member_blocks != first_blocks {
                    return Err(PlanError::UnequalMemberCapacity);
                }
                ranges.push(AffectedRange {
                    member_uuid: member.member_uuid,
                    area: AffectedArea::DataArea,
                    start_block: ODF_RESERVED_BLOCKS,
                    block_count: blocks_per_member,
                });
            }
            (
                PlanOperation::EraseVolume {
                    array_uuid: *array_uuid,
                },
                observations(array),
                ranges,
                vec![PlanWarning::DataAreaWillBeErased { blocks_per_member }],
                None,
            )
        }
        PlanRequest::SetDegradedWrites {
            array_uuid,
            enabled,
        } => {
            let array = find_array(world, array_uuid).ok_or(PlanError::ArrayNotFound)?;
            validate_array_shape(array)?;
            let degraded = matches!(array.phase, ArrayPhase::Degraded | ArrayPhase::Rebuilding);
            if *enabled {
                if !degraded || array.degraded_writes_enabled {
                    return Err(PlanError::InvalidArrayState);
                }
            } else if !array.degraded_writes_enabled {
                return Err(PlanError::InvalidArrayState);
            }
            let mut warnings = Vec::new();
            if *enabled {
                warnings.push(PlanWarning::ExplicitDegradedWrites);
                if degraded {
                    warnings.push(PlanWarning::DegradedArray);
                }
            }
            (
                PlanOperation::SetDegradedWrites {
                    array_uuid: *array_uuid,
                    enabled: *enabled,
                },
                observations(array),
                Vec::new(),
                warnings,
                None,
            )
        }
        PlanRequest::CertifyDevice { member } | PlanRequest::ZeroDevice { member } => {
            let target = maintenance_member(world, member)?;
            let operation = match request {
                PlanRequest::CertifyDevice { member } => {
                    PlanOperation::CertifyDevice { member: *member }
                }
                PlanRequest::ZeroDevice { member } => PlanOperation::ZeroDevice { member: *member },
                _ => unreachable!(),
            };
            (
                operation,
                vec![MemberObservation {
                    identity: *member,
                    state: target.state,
                    generation: target.generation,
                    member_blocks: target.member_blocks,
                }],
                vec![AffectedRange {
                    member_uuid: member.member_uuid,
                    area: AffectedArea::WholeDevice,
                    start_block: 0,
                    block_count: target.member_blocks,
                }],
                vec![
                    PlanWarning::DeviceDataWillBeOverwritten,
                    PlanWarning::NotSecureErase,
                ],
                None,
            )
        }
        PlanRequest::QuickZeroDevice { member } => {
            let target = maintenance_member(world, member)?;
            (
                PlanOperation::QuickZeroDevice { member: *member },
                vec![MemberObservation {
                    identity: *member,
                    state: target.state,
                    generation: target.generation,
                    member_blocks: target.member_blocks,
                }],
                metadata_ranges(member, target.member_blocks)?,
                vec![
                    PlanWarning::OdfMetadataWillBeClearedByQuickZero,
                    PlanWarning::NotSecureErase,
                ],
                None,
            )
        }
        PlanRequest::SetProtection {
            array_uuid,
            protected,
        } => {
            let array = find_array(world, array_uuid).ok_or(PlanError::ArrayNotFound)?;
            validate_array_shape(array)?;
            if array.protected == *protected {
                return Err(PlanError::InvalidArrayState);
            }
            let warning = if *protected {
                PlanWarning::ProtectionWillBeEnabled
            } else {
                PlanWarning::ProtectionWillBeDisabled
            };
            (
                PlanOperation::SetProtection {
                    array_uuid: *array_uuid,
                    protected: *protected,
                },
                observations(array),
                Vec::new(),
                vec![warning],
                None,
            )
        }
        PlanRequest::RemoveMember { array_uuid, member } => {
            let array = find_array(world, array_uuid).ok_or(PlanError::ArrayNotFound)?;
            if array.protected {
                return Err(PlanError::ArrayProtected);
            }
            validate_array_shape(array)?;
            if !member.is_valid() {
                return Err(PlanError::InvalidMemberIdentity);
            }
            if array.geometry.level() != RaidLevel::Raid1 {
                return Err(PlanError::MemberRemovalUnsupported);
            }
            if array.members.len() < 3 {
                return Err(PlanError::MemberRemovalUnsupported);
            }
            let target_index = array
                .members
                .iter()
                .position(|candidate| candidate.identity() == *member)
                .ok_or(PlanError::MemberNotAvailable)?;
            let target = &array.members[target_index];
            if !matches!(target.state, MemberState::InSync | MemberState::Missing) {
                return Err(PlanError::InvalidArrayState);
            }
            let remaining: Vec<&MemberSnapshot> = array
                .members
                .iter()
                .enumerate()
                .filter(|(index, _)| *index != target_index)
                .map(|(_, candidate)| candidate)
                .collect();
            if remaining
                .iter()
                .any(|candidate| candidate.state != MemberState::InSync)
            {
                return Err(PlanError::InvalidArrayState);
            }
            let new_members =
                u16::try_from(remaining.len()).map_err(|_| PlanError::MemberRemovalUnsupported)?;
            Geometry::new(
                RaidLevel::Raid1,
                new_members,
                array.geometry.stripe_blocks(),
            )
            .map_err(|_| PlanError::MemberRemovalUnsupported)?;
            let mut ranges = Vec::new();
            for candidate in &remaining {
                ranges.extend(metadata_ranges(
                    &candidate.identity(),
                    candidate.member_blocks,
                )?);
            }
            let mut warnings = vec![
                PlanWarning::MemberWillBeRemoved,
                PlanWarning::MirrorDepthReduced,
            ];
            if target.state == MemberState::InSync {
                ranges.extend(metadata_ranges(member, target.member_blocks)?);
                warnings.push(PlanWarning::MemberMetadataWillBeCleared);
            }
            (
                PlanOperation::RemoveMember {
                    array_uuid: *array_uuid,
                    member: *member,
                },
                observations(array),
                ranges,
                warnings,
                None,
            )
        }
    };

    let mut plan = Plan {
        operation,
        observations,
        affected_ranges,
        warnings,
        capacity_blocks,
        state_digest,
        digest: [0u8; 32],
    };
    plan.digest = plan.computed_digest();
    Ok(plan)
}

fn encode_warning(encoder: &mut Encoder, warning: PlanWarning) {
    match warning {
        PlanWarning::MetadataOnlyOperation => encoder.u8(1),
        PlanWarning::ArrayMetadataWillBeCleared => encoder.u8(2),
        PlanWarning::DataAreaWillBeErased { blocks_per_member } => {
            encoder.u8(3);
            encoder.u64(blocks_per_member);
        }
        PlanWarning::NoRedundancy => encoder.u8(4),
        PlanWarning::DegradedArray => encoder.u8(5),
        PlanWarning::ExplicitDegradedWrites => encoder.u8(6),
        PlanWarning::UnavailableMembersNotModified { count } => {
            encoder.u8(7);
            encoder.u32(count);
        }
        PlanWarning::DeviceDataWillBeOverwritten => encoder.u8(8),
        PlanWarning::OdfMetadataWillBeClearedByQuickZero => encoder.u8(9),
        PlanWarning::NotSecureErase => encoder.u8(10),
        PlanWarning::ProtectionWillBeEnabled => encoder.u8(11),
        PlanWarning::ProtectionWillBeDisabled => encoder.u8(12),
        PlanWarning::MemberWillBeRemoved => encoder.u8(13),
        PlanWarning::MirrorDepthReduced => encoder.u8(14),
        PlanWarning::MemberMetadataWillBeCleared => encoder.u8(15),
    }
}

fn compute_plan_digest(plan: &Plan) -> [u8; 32] {
    let mut encoder = Encoder::new();
    encoder.bytes(PLAN_DIGEST_DOMAIN);
    encoder.u8(DIGEST_VERSION);
    match &plan.operation {
        PlanOperation::CreateArray {
            array_uuid,
            geometry,
            member_identities,
        } => {
            encoder.u8(1);
            encoder.bytes(array_uuid);
            encoder.geometry(geometry);
            encoder.u32(u32::try_from(member_identities.len()).unwrap_or(u32::MAX));
            for identity in member_identities {
                encoder.identity(identity);
            }
        }
        PlanOperation::DeleteArray { array_uuid } => {
            encoder.u8(2);
            encoder.bytes(array_uuid);
        }
        PlanOperation::EraseVolume { array_uuid } => {
            encoder.u8(3);
            encoder.bytes(array_uuid);
        }
        PlanOperation::SetDegradedWrites {
            array_uuid,
            enabled,
        } => {
            encoder.u8(4);
            encoder.bytes(array_uuid);
            encoder.bool(*enabled);
        }
        PlanOperation::CertifyDevice { member } => {
            encoder.u8(5);
            encoder.identity(member);
        }
        PlanOperation::ZeroDevice { member } => {
            encoder.u8(6);
            encoder.identity(member);
        }
        PlanOperation::QuickZeroDevice { member } => {
            encoder.u8(7);
            encoder.identity(member);
        }
        PlanOperation::SetProtection {
            array_uuid,
            protected,
        } => {
            encoder.u8(8);
            encoder.bytes(array_uuid);
            encoder.bool(*protected);
        }
        PlanOperation::RemoveMember { array_uuid, member } => {
            encoder.u8(9);
            encoder.bytes(array_uuid);
            encoder.identity(member);
        }
    }
    match plan.capacity_blocks {
        Some(value) => {
            encoder.u8(1);
            encoder.u64(value);
        }
        None => encoder.u8(0),
    }
    encoder.u32(u32::try_from(plan.observations.len()).unwrap_or(u32::MAX));
    for observation in &plan.observations {
        encoder.identity(&observation.identity);
        encoder.u8(member_state_code(observation.state));
        encoder.u64(observation.generation);
        encoder.u64(observation.member_blocks);
    }
    encoder.u32(u32::try_from(plan.affected_ranges.len()).unwrap_or(u32::MAX));
    for range in &plan.affected_ranges {
        encoder.bytes(&range.member_uuid);
        encoder.u8(match range.area {
            AffectedArea::Metadata => 0,
            AffectedArea::DataArea => 1,
            AffectedArea::WholeDevice => 2,
        });
        encoder.u64(range.start_block);
        encoder.u64(range.block_count);
    }
    encoder.u32(u32::try_from(plan.warnings.len()).unwrap_or(u32::MAX));
    for warning in &plan.warnings {
        encode_warning(&mut encoder, *warning);
    }
    encoder.bytes(&plan.state_digest);
    sha256(&encoder.bytes)
}

fn request_from_operation(operation: &PlanOperation) -> PlanRequest {
    match operation {
        PlanOperation::CreateArray {
            array_uuid,
            geometry,
            member_identities,
        } => PlanRequest::CreateArray {
            array_uuid: *array_uuid,
            geometry: *geometry,
            members: member_identities.clone(),
        },
        PlanOperation::DeleteArray { array_uuid } => PlanRequest::DeleteArray {
            array_uuid: *array_uuid,
        },
        PlanOperation::EraseVolume { array_uuid } => PlanRequest::EraseVolume {
            array_uuid: *array_uuid,
        },
        PlanOperation::SetDegradedWrites {
            array_uuid,
            enabled,
        } => PlanRequest::SetDegradedWrites {
            array_uuid: *array_uuid,
            enabled: *enabled,
        },
        PlanOperation::CertifyDevice { member } => PlanRequest::CertifyDevice { member: *member },
        PlanOperation::ZeroDevice { member } => PlanRequest::ZeroDevice { member: *member },
        PlanOperation::QuickZeroDevice { member } => {
            PlanRequest::QuickZeroDevice { member: *member }
        }
        PlanOperation::SetProtection {
            array_uuid,
            protected,
        } => PlanRequest::SetProtection {
            array_uuid: *array_uuid,
            protected: *protected,
        },
        PlanOperation::RemoveMember { array_uuid, member } => PlanRequest::RemoveMember {
            array_uuid: *array_uuid,
            member: *member,
        },
    }
}

fn apply_operation(operation: &PlanOperation, world: &mut WorldSnapshot) -> Result<(), ApplyError> {
    match operation {
        PlanOperation::CreateArray {
            array_uuid,
            geometry,
            member_identities,
        } => {
            let mut new_members = Vec::with_capacity(member_identities.len());
            for identity in member_identities {
                let snapshot = world
                    .unassigned_members
                    .iter()
                    .find(|member| member.identity() == *identity)
                    .ok_or(ApplyError::PlanMismatch)?;
                let mut created = snapshot.clone();
                created.state = MemberState::InSync;
                created.generation = 1;
                new_members.push(created);
            }
            world.unassigned_members.retain(|member| {
                !member_identities
                    .iter()
                    .any(|identity| member.identity() == *identity)
            });
            world.arrays.push(ArraySnapshot {
                array_uuid: *array_uuid,
                geometry: *geometry,
                phase: ArrayPhase::Clean,
                degraded_writes_enabled: false,
                protected: false,
                generation: 1,
                members: new_members,
            });
            world.arrays.sort_by_key(|left| left.array_uuid);
            Ok(())
        }
        PlanOperation::DeleteArray { array_uuid } => {
            let index = world
                .arrays
                .iter()
                .position(|array| &array.array_uuid == array_uuid)
                .ok_or(ApplyError::PlanMismatch)?;
            let array = world.arrays.remove(index);
            world.unassigned_members.extend(array.members);
            world.unassigned_members.sort_by(|left, right| {
                (left.member_uuid, left.device_fingerprint)
                    .cmp(&(right.member_uuid, right.device_fingerprint))
            });
            Ok(())
        }
        PlanOperation::EraseVolume { array_uuid } => {
            if find_array(world, array_uuid).is_none() {
                return Err(ApplyError::PlanMismatch);
            }
            // Data content is not modeled in the world snapshot; the revision
            // bump in apply_plan invalidates the plan.
            Ok(())
        }
        PlanOperation::SetDegradedWrites {
            array_uuid,
            enabled,
        } => {
            let array = world
                .arrays
                .iter_mut()
                .find(|array| &array.array_uuid == array_uuid)
                .ok_or(ApplyError::PlanMismatch)?;
            array.degraded_writes_enabled = *enabled;
            Ok(())
        }
        PlanOperation::CertifyDevice { member }
        | PlanOperation::ZeroDevice { member }
        | PlanOperation::QuickZeroDevice { member } => {
            let target = world
                .unassigned_members
                .iter_mut()
                .find(|snapshot| snapshot.identity() == *member)
                .ok_or(ApplyError::PlanMismatch)?;
            target.generation = 0;
            Ok(())
        }
        PlanOperation::SetProtection {
            array_uuid,
            protected,
        } => {
            let array = world
                .arrays
                .iter_mut()
                .find(|array| &array.array_uuid == array_uuid)
                .ok_or(ApplyError::PlanMismatch)?;
            array.protected = *protected;
            Ok(())
        }
        PlanOperation::RemoveMember { array_uuid, member } => {
            let detached = {
                let array = world
                    .arrays
                    .iter_mut()
                    .find(|array| &array.array_uuid == array_uuid)
                    .ok_or(ApplyError::PlanMismatch)?;
                if array.protected || array.geometry.level() != RaidLevel::Raid1 {
                    return Err(ApplyError::PlanMismatch);
                }
                let index = array
                    .members
                    .iter()
                    .position(|candidate| candidate.identity() == *member)
                    .ok_or(ApplyError::PlanMismatch)?;
                let target = array.members.remove(index);
                let new_members =
                    u16::try_from(array.members.len()).map_err(|_| ApplyError::PlanMismatch)?;
                array.geometry = Geometry::new(
                    RaidLevel::Raid1,
                    new_members,
                    array.geometry.stripe_blocks(),
                )
                .map_err(|_| ApplyError::PlanMismatch)?;
                array.generation = array.generation.saturating_add(1);
                for remaining in &mut array.members {
                    remaining.state = MemberState::InSync;
                    remaining.generation = array.generation;
                }
                array.phase = ArrayPhase::Clean;
                (target.state == MemberState::InSync).then_some(target)
            };
            if let Some(target) = detached {
                let mut target = target;
                target.state = MemberState::InSync;
                target.generation = 0;
                world.unassigned_members.push(target);
                world.unassigned_members.sort_by(|left, right| {
                    (left.member_uuid, left.device_fingerprint)
                        .cmp(&(right.member_uuid, right.device_fingerprint))
                });
            }
            Ok(())
        }
    }
}

/// Validate a plan and confirmation against the current world, apply the
/// mutation to the in-memory world, and append an audit entry.
///
/// Nothing is mutated when any check fails. A stale plan (world digest
/// changed), an expired or mismatched confirmation, a tampered plan, or a plan
/// that no longer matches freshly generated preconditions is rejected.
pub fn apply_plan(
    plan: &Plan,
    confirmation: &Confirmation,
    world: &mut WorldSnapshot,
    now: u64,
    actor: &str,
    audit: &mut AuditLog,
) -> Result<AuditEntry, ApplyError> {
    if plan.digest != plan.computed_digest() {
        return Err(ApplyError::PlanTampered);
    }
    if confirmation.plan_digest != plan.digest {
        return Err(ApplyError::ConfirmationDigestMismatch);
    }
    if confirmation.expires_at <= confirmation.issued_at
        || confirmation.expires_at - confirmation.issued_at > MAX_CONFIRMATION_TTL_SECONDS
    {
        return Err(ApplyError::InvalidConfirmation);
    }
    if now < confirmation.issued_at {
        return Err(ApplyError::ConfirmationNotYetValid);
    }
    if now > confirmation.expires_at {
        return Err(ApplyError::ConfirmationExpired);
    }

    let before = world.digest();
    if before != plan.state_digest {
        return Err(ApplyError::StaleState);
    }

    let request = request_from_operation(&plan.operation);
    let expected = create_plan(&request, world).map_err(ApplyError::PlanError)?;
    if expected != *plan {
        return Err(ApplyError::PlanMismatch);
    }

    let mut next = world.clone();
    apply_operation(&plan.operation, &mut next)?;
    next.revision = next
        .revision
        .checked_add(1)
        .ok_or(ApplyError::AuditOverflow)?;
    let after = next.digest();
    let sequence = audit.next_sequence;
    let next_sequence = sequence.checked_add(1).ok_or(ApplyError::AuditOverflow)?;
    let entry = AuditEntry {
        sequence,
        timestamp: now,
        actor: String::from(actor),
        plan_digest: plan.digest,
        operation: plan.operation.clone(),
        state_digest_before: before,
        state_digest_after: after,
    };
    *world = next;
    audit.entries.push(entry.clone());
    audit.next_sequence = next_sequence;
    Ok(entry)
}
