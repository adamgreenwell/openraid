//! ODF v1 member superblock encoding and validation.

use crate::crc32c::crc32c;
use crate::types::{BLOCK_SIZE, Geometry, GeometryError, RaidLevel};

/// Fixed size of one ODF superblock in bytes.
pub const SUPERBLOCK_SIZE: usize = 4096;

/// ODF format version implemented by this module.
pub const FORMAT_VERSION_MAJOR: u16 = 1;
pub const FORMAT_VERSION_MINOR: u16 = 0;

/// ASCII magic at the start of every superblock.
pub const MAGIC: [u8; 8] = *b"OPENRAID";

/// Number of logical blocks reserved at the start of every member.
/// Blocks 0 and 1 hold superblock copies; blocks 2..15 are reserved.
pub const HEAD_RESERVED_BLOCKS: u64 = 16;

/// Number of logical blocks reserved at the end of every member.
/// Blocks `member_blocks - 16 .. member_blocks - 2` are reserved;
/// blocks `member_blocks - 2` and `member_blocks - 1` hold superblock copies.
pub const TAIL_RESERVED_BLOCKS: u64 = 16;

/// First logical block available to array data.
pub const DATA_START_BLOCK: u64 = HEAD_RESERVED_BLOCKS;

/// Smallest member this codec accepts. The smallest valid layout is 16 head
/// blocks, 16 tail blocks, and at least 32 data blocks.
pub const MIN_MEMBER_BLOCKS: u64 = 64;

/// There are four independently checksummed superblock copies per member.
pub const SUPERBLOCK_COPIES: u8 = 4;

/// Recommended publication order: tail backup, tail primary, head backup,
/// head primary. Higher-generation valid copies win during import.
pub const COPY_PUBLISH_ORDER: [u8; 4] = [3, 2, 1, 0];

const OFF_MAGIC: usize = 0;
const OFF_MAJOR: usize = 8;
const OFF_MINOR: usize = 10;
const OFF_SUPERBLOCK_SIZE: usize = 12;
const OFF_GENERATION: usize = 16;
const OFF_FLAGS: usize = 24;
const OFF_ARRAY_UUID: usize = 32;
const OFF_MEMBER_UUID: usize = 48;
const OFF_FINGERPRINT: usize = 64;
const OFF_MEMBER_BLOCKS: usize = 96;
const OFF_DATA_START: usize = 104;
const OFF_DATA_END: usize = 112;
const OFF_STRIPE_BLOCKS: usize = 120;
const OFF_BLOCK_SIZE: usize = 124;
const OFF_MEMBERS: usize = 128;
const OFF_DATA_MEMBERS: usize = 130;
const OFF_RAID_LEVEL: usize = 132;
const OFF_PARITY_MEMBERS: usize = 133;
const OFF_COPY_ID: usize = 134;
const OFF_RESERVED: usize = 136;
const OFF_CHECKSUM: usize = SUPERBLOCK_SIZE - 4;

/// Errors returned while encoding or decoding ODF metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormatError {
    InvalidLength,
    InvalidMagic,
    UnsupportedVersion,
    UnsupportedHeaderSize,
    UnsupportedBlockSize,
    UnsupportedFlags,
    InvalidGeneration,
    InvalidCopyId,
    ZeroUuid,
    ZeroFingerprint,
    InvalidMemberBlocks,
    InvalidDataBounds,
    NonZeroReserved,
    ChecksumMismatch,
    InvalidRaidLevel,
    Geometry(GeometryError),
    GeometryFieldMismatch,
}

impl From<GeometryError> for FormatError {
    fn from(value: GeometryError) -> Self {
        Self::Geometry(value)
    }
}

/// Decoded ODF v1 member superblock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Superblock {
    pub generation: u64,
    pub flags: u64,
    pub copy_id: u16,
    pub array_uuid: [u8; 16],
    pub member_uuid: [u8; 16],
    pub device_fingerprint: [u8; 32],
    pub member_blocks: u64,
    pub data_start_block: u64,
    pub data_end_block: u64,
    pub geometry: Geometry,
}

fn all_zero(bytes: &[u8]) -> bool {
    bytes.iter().all(|byte| *byte == 0)
}

fn put_u16(buffer: &mut [u8], offset: usize, value: u16) {
    let bytes = value.to_le_bytes();
    buffer[offset] = bytes[0];
    buffer[offset + 1] = bytes[1];
}

fn put_u32(buffer: &mut [u8], offset: usize, value: u32) {
    let bytes = value.to_le_bytes();
    buffer[offset..offset + 4].copy_from_slice(&bytes);
}

fn put_u64(buffer: &mut [u8], offset: usize, value: u64) {
    let bytes = value.to_le_bytes();
    buffer[offset..offset + 8].copy_from_slice(&bytes);
}

fn get_u16(buffer: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([buffer[offset], buffer[offset + 1]])
}

fn get_u32(buffer: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        buffer[offset],
        buffer[offset + 1],
        buffer[offset + 2],
        buffer[offset + 3],
    ])
}

fn get_u64(buffer: &[u8], offset: usize) -> u64 {
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&buffer[offset..offset + 8]);
    u64::from_le_bytes(bytes)
}

impl Superblock {
    /// Construct and validate a v1 member superblock.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        geometry: Geometry,
        array_uuid: [u8; 16],
        member_uuid: [u8; 16],
        device_fingerprint: [u8; 32],
        member_blocks: u64,
        generation: u64,
        copy_id: u16,
    ) -> Result<Self, FormatError> {
        if member_blocks < MIN_MEMBER_BLOCKS {
            return Err(FormatError::InvalidMemberBlocks);
        }
        let data_end_block = member_blocks - TAIL_RESERVED_BLOCKS;
        let value = Self {
            generation,
            flags: 0,
            copy_id,
            array_uuid,
            member_uuid,
            device_fingerprint,
            member_blocks,
            data_start_block: DATA_START_BLOCK,
            data_end_block,
            geometry,
        };
        value.validate()?;
        Ok(value)
    }

    fn validate(&self) -> Result<(), FormatError> {
        if self.flags != 0 {
            return Err(FormatError::UnsupportedFlags);
        }
        if self.generation == 0 {
            return Err(FormatError::InvalidGeneration);
        }
        if self.copy_id >= u16::from(SUPERBLOCK_COPIES) {
            return Err(FormatError::InvalidCopyId);
        }
        if all_zero(&self.array_uuid) || all_zero(&self.member_uuid) {
            return Err(FormatError::ZeroUuid);
        }
        if all_zero(&self.device_fingerprint) {
            return Err(FormatError::ZeroFingerprint);
        }
        if self.member_blocks < MIN_MEMBER_BLOCKS {
            return Err(FormatError::InvalidMemberBlocks);
        }
        let expected_data_end = self.member_blocks - TAIL_RESERVED_BLOCKS;
        if self.data_start_block != DATA_START_BLOCK || self.data_end_block != expected_data_end {
            return Err(FormatError::InvalidDataBounds);
        }
        let data_blocks = self.data_blocks();
        if data_blocks < u64::from(self.geometry.stripe_blocks()) {
            return Err(FormatError::InvalidMemberBlocks);
        }
        Ok(())
    }

    /// Number of data blocks available per member after both reserved regions.
    pub const fn data_blocks(&self) -> u64 {
        self.data_end_block - self.data_start_block
    }

    /// Logical usable capacity for this member after the geometry's stripe
    /// rounding rule is applied.
    pub fn usable_blocks(&self) -> Result<u64, FormatError> {
        self.geometry
            .usable_blocks(self.data_blocks())
            .map_err(FormatError::from)
    }

    /// Encode this superblock into one 4096-byte block.
    pub fn encode(&self) -> Result<[u8; SUPERBLOCK_SIZE], FormatError> {
        self.validate()?;
        let mut block = [0u8; SUPERBLOCK_SIZE];
        block[OFF_MAGIC..OFF_MAGIC + MAGIC.len()].copy_from_slice(&MAGIC);
        put_u16(&mut block, OFF_MAJOR, FORMAT_VERSION_MAJOR);
        put_u16(&mut block, OFF_MINOR, FORMAT_VERSION_MINOR);
        put_u32(&mut block, OFF_SUPERBLOCK_SIZE, SUPERBLOCK_SIZE as u32);
        put_u64(&mut block, OFF_GENERATION, self.generation);
        put_u64(&mut block, OFF_FLAGS, self.flags);
        block[OFF_ARRAY_UUID..OFF_ARRAY_UUID + 16].copy_from_slice(&self.array_uuid);
        block[OFF_MEMBER_UUID..OFF_MEMBER_UUID + 16].copy_from_slice(&self.member_uuid);
        block[OFF_FINGERPRINT..OFF_FINGERPRINT + 32].copy_from_slice(&self.device_fingerprint);
        put_u64(&mut block, OFF_MEMBER_BLOCKS, self.member_blocks);
        put_u64(&mut block, OFF_DATA_START, self.data_start_block);
        put_u64(&mut block, OFF_DATA_END, self.data_end_block);
        put_u32(&mut block, OFF_STRIPE_BLOCKS, self.geometry.stripe_blocks());
        put_u32(&mut block, OFF_BLOCK_SIZE, BLOCK_SIZE as u32);
        put_u16(&mut block, OFF_MEMBERS, self.geometry.members());
        put_u16(&mut block, OFF_DATA_MEMBERS, self.geometry.data_members());
        block[OFF_RAID_LEVEL] = self.geometry.level().code();
        block[OFF_PARITY_MEMBERS] = self.geometry.parity_members();
        put_u16(&mut block, OFF_COPY_ID, self.copy_id);
        let checksum = crc32c(&block[..OFF_CHECKSUM]);
        put_u32(&mut block, OFF_CHECKSUM, checksum);
        Ok(block)
    }

    /// Decode and validate a 4096-byte superblock.
    pub fn decode(block: &[u8]) -> Result<Self, FormatError> {
        if block.len() != SUPERBLOCK_SIZE {
            return Err(FormatError::InvalidLength);
        }
        if block[OFF_MAGIC..OFF_MAGIC + MAGIC.len()] != MAGIC {
            return Err(FormatError::InvalidMagic);
        }
        let major = get_u16(block, OFF_MAJOR);
        let minor = get_u16(block, OFF_MINOR);
        if major != FORMAT_VERSION_MAJOR || minor != FORMAT_VERSION_MINOR {
            return Err(FormatError::UnsupportedVersion);
        }
        if get_u32(block, OFF_SUPERBLOCK_SIZE) != SUPERBLOCK_SIZE as u32 {
            return Err(FormatError::UnsupportedHeaderSize);
        }
        let stored_checksum = get_u32(block, OFF_CHECKSUM);
        if stored_checksum != crc32c(&block[..OFF_CHECKSUM]) {
            return Err(FormatError::ChecksumMismatch);
        }
        if get_u32(block, OFF_BLOCK_SIZE) != BLOCK_SIZE as u32 {
            return Err(FormatError::UnsupportedBlockSize);
        }
        let level_code = block[OFF_RAID_LEVEL];
        let level = RaidLevel::from_code(level_code).ok_or(FormatError::InvalidRaidLevel)?;
        let stripe_blocks = get_u32(block, OFF_STRIPE_BLOCKS);
        let members = get_u16(block, OFF_MEMBERS);
        let geometry = Geometry::new(level, members, stripe_blocks)?;
        if get_u16(block, OFF_DATA_MEMBERS) != geometry.data_members()
            || block[OFF_PARITY_MEMBERS] != geometry.parity_members()
        {
            return Err(FormatError::GeometryFieldMismatch);
        }

        let mut array_uuid = [0u8; 16];
        array_uuid.copy_from_slice(&block[OFF_ARRAY_UUID..OFF_ARRAY_UUID + 16]);
        let mut member_uuid = [0u8; 16];
        member_uuid.copy_from_slice(&block[OFF_MEMBER_UUID..OFF_MEMBER_UUID + 16]);
        let mut device_fingerprint = [0u8; 32];
        device_fingerprint.copy_from_slice(&block[OFF_FINGERPRINT..OFF_FINGERPRINT + 32]);
        let value = Self {
            generation: get_u64(block, OFF_GENERATION),
            flags: get_u64(block, OFF_FLAGS),
            copy_id: get_u16(block, OFF_COPY_ID),
            array_uuid,
            member_uuid,
            device_fingerprint,
            member_blocks: get_u64(block, OFF_MEMBER_BLOCKS),
            data_start_block: get_u64(block, OFF_DATA_START),
            data_end_block: get_u64(block, OFF_DATA_END),
            geometry,
        };
        value.validate()?;
        if block[OFF_RESERVED..OFF_CHECKSUM]
            .iter()
            .any(|byte| *byte != 0)
        {
            return Err(FormatError::NonZeroReserved);
        }
        Ok(value)
    }
}

/// Block holding a particular superblock copy.
///
/// Copy ids 0 and 1 are at blocks 0 and 1. Copy ids 2 and 3 are at the last
/// two blocks of the member.
pub fn copy_block(copy_id: u8, member_blocks: u64) -> Result<u64, FormatError> {
    if member_blocks < MIN_MEMBER_BLOCKS {
        return Err(FormatError::InvalidMemberBlocks);
    }
    match copy_id {
        0 => Ok(0),
        1 => Ok(1),
        2 => Ok(member_blocks - 2),
        3 => Ok(member_blocks - 1),
        _ => Err(FormatError::InvalidCopyId),
    }
}

/// Result of choosing one superblock from a member's four physical copies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SuperblockSelection {
    /// Highest-generation valid copy.
    pub superblock: Superblock,
    /// Bit mask of slots that held a valid, self-consistent copy.
    pub valid_copy_mask: u8,
}

/// Errors from selecting among the four physical superblock copies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopySetError {
    /// Every supplied copy failed decoding.
    NoValidCopies,
    /// Two valid copies claim the same copy id.
    DuplicateCopyId { copy_id: u16 },
    /// A copy's id does not match the physical slot it occupied.
    CopyIdMismatch { slot: u8, actual: u16 },
    /// Valid copies disagree on identity, geometry, capacity, or flags.
    ConflictingIdentity { copy_id: u16 },
}

/// Select the highest-generation valid superblock from the four physical
/// copies.
///
/// `copies` is in physical slot order: head A (copy 0), head B (copy 1),
/// tail A (copy 2), tail B (copy 3). Invalid copies are ignored so a crash
/// during publication can still leave an older copy readable. A valid copy
/// whose id does not match its slot, a duplicate copy id, or any semantic
/// disagreement between valid copies is rejected rather than guessed at.
pub fn select_superblock(
    copies: [&[u8]; SUPERBLOCK_COPIES as usize],
) -> Result<SuperblockSelection, CopySetError> {
    let mut seen = [false; SUPERBLOCK_COPIES as usize];
    let mut valid_copy_mask = 0u8;
    let mut reference: Option<Superblock> = None;
    let mut selected: Option<Superblock> = None;

    for (slot, bytes) in copies.iter().enumerate() {
        let Ok(copy) = Superblock::decode(bytes) else {
            continue;
        };
        let copy_index = usize::from(copy.copy_id);
        if seen[copy_index] {
            return Err(CopySetError::DuplicateCopyId {
                copy_id: copy.copy_id,
            });
        }
        seen[copy_index] = true;
        if copy.copy_id != slot as u16 {
            return Err(CopySetError::CopyIdMismatch {
                slot: slot as u8,
                actual: copy.copy_id,
            });
        }
        if let Some(first) = reference {
            let same_identity = first.array_uuid == copy.array_uuid
                && first.member_uuid == copy.member_uuid
                && first.device_fingerprint == copy.device_fingerprint
                && first.geometry == copy.geometry
                && first.member_blocks == copy.member_blocks
                && first.data_start_block == copy.data_start_block
                && first.data_end_block == copy.data_end_block
                && first.flags == copy.flags;
            if !same_identity {
                return Err(CopySetError::ConflictingIdentity {
                    copy_id: copy.copy_id,
                });
            }
        } else {
            reference = Some(copy);
        }
        valid_copy_mask |= 1 << slot;
        if selected.is_none_or(|current| copy.generation > current.generation) {
            selected = Some(copy);
        }
    }

    let superblock = selected.ok_or(CopySetError::NoValidCopies)?;
    Ok(SuperblockSelection {
        superblock,
        valid_copy_mask,
    })
}
