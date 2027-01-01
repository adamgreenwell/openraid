//! RAID geometry, address mapping, and member-role rules.

/// Logical block size used by the core mapping layer.
pub const BLOCK_SIZE: usize = 4096;

/// Maximum members in one array. This keeps every data coefficient inside the
/// 255 non-zero elements of GF(2^8).
pub const MAX_MEMBERS: u16 = 255;

/// Supported OpenRAID data layouts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RaidLevel {
    NonRaid,
    Raid0,
    Raid1,
    Raid4,
    Raid5,
    Raid6,
    Raid6Plus,
    Raid10,
}

impl RaidLevel {
    /// Stable spelling used in specifications and conformance vectors.
    pub const fn name(self) -> &'static str {
        match self {
            Self::NonRaid => "nonraid",
            Self::Raid0 => "raid0",
            Self::Raid1 => "raid1",
            Self::Raid4 => "raid4",
            Self::Raid5 => "raid5",
            Self::Raid6 => "raid6",
            Self::Raid6Plus => "raid6plus",
            Self::Raid10 => "raid10",
        }
    }

    /// Parse the stable spelling used in specifications and test vectors.
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "nonraid" => Some(Self::NonRaid),
            "raid0" => Some(Self::Raid0),
            "raid1" => Some(Self::Raid1),
            "raid4" => Some(Self::Raid4),
            "raid5" => Some(Self::Raid5),
            "raid6" => Some(Self::Raid6),
            "raid6plus" => Some(Self::Raid6Plus),
            "raid10" => Some(Self::Raid10),
            _ => None,
        }
    }

    /// Numeric code stored in ODF superblocks.
    pub const fn code(self) -> u8 {
        match self {
            Self::NonRaid => 0,
            Self::Raid0 => 1,
            Self::Raid1 => 2,
            Self::Raid4 => 3,
            Self::Raid5 => 4,
            Self::Raid6 => 5,
            Self::Raid6Plus => 6,
            Self::Raid10 => 7,
        }
    }

    /// Decode the numeric code stored in ODF superblocks.
    pub const fn from_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::NonRaid),
            1 => Some(Self::Raid0),
            2 => Some(Self::Raid1),
            3 => Some(Self::Raid4),
            4 => Some(Self::Raid5),
            5 => Some(Self::Raid6),
            6 => Some(Self::Raid6Plus),
            7 => Some(Self::Raid10),
            _ => None,
        }
    }
}

/// Errors returned by geometry, mapping, and capacity operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GeometryError {
    ZeroStripeBlocks,
    StripeBlocksNotPowerOfTwo,
    InvalidMemberCount,
    NotEnoughMembers,
    Raid10RequiresEvenMembers,
    InvalidDataSlot,
    InvalidMember,
    CopyBufferTooSmall,
    ArithmeticOverflow,
    RangeOutOfCapacity,
}

/// Validated layout geometry.
///
/// `stripe_blocks` is the number of logical blocks per member in one stripe
/// unit. Member capacities passed to capacity helpers are the number of
/// usable 4096-byte blocks per member after format metadata is reserved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Geometry {
    level: RaidLevel,
    members: u16,
    stripe_blocks: u32,
}

impl Geometry {
    /// Validate and construct a geometry.
    pub fn new(level: RaidLevel, members: u16, stripe_blocks: u32) -> Result<Self, GeometryError> {
        if stripe_blocks == 0 {
            return Err(GeometryError::ZeroStripeBlocks);
        }
        if !stripe_blocks.is_power_of_two() {
            return Err(GeometryError::StripeBlocksNotPowerOfTwo);
        }
        if members == 0 || members > MAX_MEMBERS {
            return Err(GeometryError::InvalidMemberCount);
        }
        match level {
            RaidLevel::NonRaid if members != 1 => return Err(GeometryError::InvalidMemberCount),
            RaidLevel::Raid0 | RaidLevel::Raid1 if members < 2 => {
                return Err(GeometryError::NotEnoughMembers);
            }
            RaidLevel::Raid4 | RaidLevel::Raid5 if members < 3 => {
                return Err(GeometryError::NotEnoughMembers);
            }
            RaidLevel::Raid6 | RaidLevel::Raid6Plus if members < 4 => {
                return Err(GeometryError::NotEnoughMembers);
            }
            RaidLevel::Raid10 => {
                if members < 4 {
                    return Err(GeometryError::NotEnoughMembers);
                }
                if !members.is_multiple_of(2) {
                    return Err(GeometryError::Raid10RequiresEvenMembers);
                }
            }
            _ => {}
        }
        Ok(Self {
            level,
            members,
            stripe_blocks,
        })
    }

    pub const fn level(&self) -> RaidLevel {
        self.level
    }

    pub const fn members(&self) -> u16 {
        self.members
    }

    pub const fn stripe_blocks(&self) -> u32 {
        self.stripe_blocks
    }

    /// Number of independent logical data streams per stripe. This is the
    /// number of data blocks (or mirror pairs) covered by one logical stripe
    /// without counting parity.
    pub const fn data_members(&self) -> u16 {
        match self.level {
            RaidLevel::NonRaid | RaidLevel::Raid1 => 1,
            RaidLevel::Raid0 => self.members,
            RaidLevel::Raid4 | RaidLevel::Raid5 => self.members - 1,
            RaidLevel::Raid6 | RaidLevel::Raid6Plus => self.members - 2,
            RaidLevel::Raid10 => self.members / 2,
        }
    }

    /// Number of parity members in each stripe.
    pub const fn parity_members(&self) -> u8 {
        match self.level {
            RaidLevel::Raid4 | RaidLevel::Raid5 => 1,
            RaidLevel::Raid6 | RaidLevel::Raid6Plus => 2,
            _ => 0,
        }
    }

    /// Number of physical copies of one logical data block.
    pub const fn copies_per_data_block(&self) -> u16 {
        match self.level {
            RaidLevel::Raid1 => self.members,
            RaidLevel::Raid10 => 2,
            _ => 1,
        }
    }

    /// Number of logical blocks in a full payload stripe.
    pub fn payload_blocks_per_stripe(&self) -> u64 {
        u64::from(self.data_members()) * u64::from(self.stripe_blocks)
    }

    /// Number of bytes in one member's stripe unit.
    pub fn stripe_bytes(&self) -> u64 {
        u64::from(self.stripe_blocks) * BLOCK_SIZE as u64
    }

    /// Number of complete payload stripes available from a member capacity.
    ///
    /// Incomplete trailing stripe units are intentionally excluded; the ODF
    /// formatter reserves or reports that tail separately.
    pub fn full_stripes(&self, member_blocks: u64) -> u64 {
        member_blocks / u64::from(self.stripe_blocks)
    }

    /// Logical capacity in 4096-byte blocks for a given per-member usable
    /// capacity. Only complete stripes are counted.
    pub fn usable_blocks(&self, member_blocks: u64) -> Result<u64, GeometryError> {
        let full = self.full_stripes(member_blocks);
        full.checked_mul(self.payload_blocks_per_stripe())
            .ok_or(GeometryError::ArithmeticOverflow)
    }

    fn validate_slot(&self, data_slot: u16) -> Result<(), GeometryError> {
        if data_slot >= self.data_members() {
            Err(GeometryError::InvalidDataSlot)
        } else {
            Ok(())
        }
    }

    /// Map a logical block address into stripe, data-slot, and in-unit offset.
    pub fn map_lba(&self, lba: u64) -> Result<LbaMapping, GeometryError> {
        let payload = self.payload_blocks_per_stripe();
        let stripe = lba / payload;
        let within = lba % payload;
        let stripe_blocks = u64::from(self.stripe_blocks);
        let data_slot = (within / stripe_blocks) as u16;
        let block_in_stripe = (within % stripe_blocks) as u32;
        self.validate_slot(data_slot)?;
        Ok(LbaMapping {
            stripe,
            data_slot,
            block_in_stripe,
        })
    }

    /// Member block offset for any copy of a mapped logical block.
    pub fn member_block(&self, mapping: &LbaMapping) -> Result<u64, GeometryError> {
        mapping
            .stripe
            .checked_mul(u64::from(self.stripe_blocks))
            .and_then(|base| base.checked_add(u64::from(mapping.block_in_stripe)))
            .ok_or(GeometryError::ArithmeticOverflow)
    }

    /// Primary (or only) physical member for a data slot in a stripe.
    ///
    /// For RAID 1 the first member is returned as the primary; for RAID 10
    /// the first-half member is primary. Use [`Self::data_copies`] to get all
    /// copies.
    pub fn primary_member(&self, stripe: u64, data_slot: u16) -> Result<u16, GeometryError> {
        self.validate_slot(data_slot)?;
        let n = u64::from(self.members);
        let slot = u64::from(data_slot);
        let p = stripe % n;
        let member = match self.level {
            RaidLevel::NonRaid | RaidLevel::Raid1 => 0,
            RaidLevel::Raid0 | RaidLevel::Raid4 | RaidLevel::Raid6Plus | RaidLevel::Raid10 => slot,
            RaidLevel::Raid5 => (p + 1 + slot) % n,
            RaidLevel::Raid6 => (p + 2 + slot) % n,
        };
        Ok(member as u16)
    }

    /// All physical members holding copies of a data slot in a stripe.
    ///
    /// `out` must have room for [`Self::copies_per_data_block`] entries.
    /// Returns the number of entries written.
    pub fn data_copies(
        &self,
        stripe: u64,
        data_slot: u16,
        out: &mut [u16],
    ) -> Result<usize, GeometryError> {
        self.validate_slot(data_slot)?;
        let copies = usize::from(self.copies_per_data_block());
        if out.len() < copies {
            return Err(GeometryError::CopyBufferTooSmall);
        }
        match self.level {
            RaidLevel::Raid1 => {
                for (index, slot) in out.iter_mut().take(copies).enumerate() {
                    *slot = index as u16;
                }
            }
            RaidLevel::Raid10 => {
                out[0] = data_slot;
                out[1] = data_slot + self.members / 2;
            }
            _ => {
                out[0] = self.primary_member(stripe, data_slot)?;
            }
        }
        Ok(copies)
    }

    /// Physical member positions of P and Q for a stripe.
    pub fn parity_placement(&self, stripe: u64) -> ParityPlacement {
        let n = u64::from(self.members);
        match self.level {
            RaidLevel::Raid4 => ParityPlacement {
                p: Some(self.members - 1),
                q: None,
            },
            RaidLevel::Raid5 => ParityPlacement {
                p: Some((stripe % n) as u16),
                q: None,
            },
            RaidLevel::Raid6 => {
                let p = (stripe % n) as u16;
                let q = ((stripe + 1) % n) as u16;
                ParityPlacement {
                    p: Some(p),
                    q: Some(q),
                }
            }
            RaidLevel::Raid6Plus => ParityPlacement {
                p: Some(self.members - 2),
                q: Some(self.members - 1),
            },
            _ => ParityPlacement { p: None, q: None },
        }
    }

    /// Role of a physical member in a stripe.
    pub fn member_role(&self, stripe: u64, member: u16) -> Result<MemberRole, GeometryError> {
        if member >= self.members {
            return Err(GeometryError::InvalidMember);
        }
        let placement = self.parity_placement(stripe);
        if placement.p == Some(member) {
            return Ok(MemberRole::ParityP);
        }
        if placement.q == Some(member) {
            return Ok(MemberRole::ParityQ);
        }
        let n = u64::from(self.members);
        let m = u64::from(member);
        let p = stripe % n;
        let slot = match self.level {
            RaidLevel::NonRaid | RaidLevel::Raid1 => 0,
            RaidLevel::Raid0 | RaidLevel::Raid4 | RaidLevel::Raid6Plus => m,
            RaidLevel::Raid5 => (m + n - p - 1) % n,
            RaidLevel::Raid6 => (m + n - p - 2) % n,
            RaidLevel::Raid10 => {
                let half = u64::from(self.members / 2);
                if m < half { m } else { m - half }
            }
        };
        Ok(MemberRole::Data(slot as u16))
    }
}

/// Result of mapping one logical block address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LbaMapping {
    pub stripe: u64,
    pub data_slot: u16,
    pub block_in_stripe: u32,
}

/// Placement of the parity members for one stripe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParityPlacement {
    pub p: Option<u16>,
    pub q: Option<u16>,
}

/// Role a physical member plays in a particular stripe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberRole {
    Data(u16),
    ParityP,
    ParityQ,
}
