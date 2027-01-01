//! Logical-range planning over a validated RAID geometry.

use alloc::vec::Vec;

use crate::types::{BLOCK_SIZE, Geometry, GeometryError};

/// Whether a plan describes read candidates or the blocks a write changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessKind {
    Read,
    Write,
}

/// Role of an affected member range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RangeRole {
    Data,
    ParityP,
    ParityQ,
}

/// A contiguous run of affected blocks on one member.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemberRange {
    pub member: u16,
    pub start_block: u64,
    pub block_count: u64,
    pub role: RangeRole,
}

impl MemberRange {
    /// Byte offset and byte length on the member, or `None` if the range
    /// cannot be represented in `u64` bytes.
    pub fn byte_range(&self) -> Option<(u64, u64)> {
        Some((
            self.start_block.checked_mul(BLOCK_SIZE as u64)?,
            self.block_count.checked_mul(BLOCK_SIZE as u64)?,
        ))
    }
}

/// Side-effect-free description of the member blocks touched by a logical range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RangePlan {
    pub lba: u64,
    pub block_count: u64,
    pub access: AccessKind,
    pub extents: Vec<MemberRange>,
}

impl RangePlan {
    /// Byte offset and byte length of the requested logical range, or `None`
    /// if it cannot be represented in `u64` bytes.
    pub fn byte_range(&self) -> Option<(u64, u64)> {
        Some((
            self.lba.checked_mul(BLOCK_SIZE as u64)?,
            self.block_count.checked_mul(BLOCK_SIZE as u64)?,
        ))
    }
}

impl Geometry {
    /// Describe the member blocks for a logical range.
    ///
    /// Data extents include every mirror copy of the requested data. For a
    /// write to a parity level, the full P (and Q) stripe unit is included for
    /// every touched stripe because parity must be read-modify-written or
    /// recomputed. Read plans list data copies only.
    ///
    /// This method validates arithmetic but not member capacity; use
    /// [`Self::plan_range_checked`] for capacity-checked plans.
    pub fn plan_range(
        &self,
        lba: u64,
        block_count: u64,
        access: AccessKind,
    ) -> Result<RangePlan, GeometryError> {
        if block_count == 0 {
            return Ok(RangePlan {
                lba,
                block_count,
                access,
                extents: Vec::new(),
            });
        }
        let end = lba
            .checked_add(block_count)
            .ok_or(GeometryError::ArithmeticOverflow)?;
        let payload = self.payload_blocks_per_stripe();
        let stripe_blocks = u64::from(self.stripe_blocks());
        let first_stripe = lba / payload;
        let last_stripe = (end - 1) / payload;
        let mut extents = Vec::new();

        for stripe in first_stripe..=last_stripe {
            let stripe_base = stripe
                .checked_mul(payload)
                .ok_or(GeometryError::ArithmeticOverflow)?;
            let stripe_end = stripe_base.saturating_add(payload);
            let local_start = lba.max(stripe_base) - stripe_base;
            let local_end = end.min(stripe_end) - stripe_base;
            let first_slot = (local_start / stripe_blocks) as u16;
            let last_slot = ((local_end - 1) / stripe_blocks) as u16;

            for slot in first_slot..=last_slot {
                let slot_base = u64::from(slot) * stripe_blocks;
                let unit_start = local_start.max(slot_base) - slot_base;
                let unit_end = local_end.min(slot_base.saturating_add(stripe_blocks)) - slot_base;
                let member_block = stripe
                    .checked_mul(stripe_blocks)
                    .and_then(|base| base.checked_add(unit_start))
                    .ok_or(GeometryError::ArithmeticOverflow)?;
                let mut copies = [0u16; 255];
                let copy_count = self.data_copies(stripe, slot, &mut copies)?;
                for &member in &copies[..copy_count] {
                    extents.push(MemberRange {
                        member,
                        start_block: member_block,
                        block_count: unit_end - unit_start,
                        role: RangeRole::Data,
                    });
                }
            }

            if access == AccessKind::Write {
                let placement = self.parity_placement(stripe);
                let base_block = stripe
                    .checked_mul(stripe_blocks)
                    .ok_or(GeometryError::ArithmeticOverflow)?;
                if let Some(member) = placement.p {
                    extents.push(MemberRange {
                        member,
                        start_block: base_block,
                        block_count: stripe_blocks,
                        role: RangeRole::ParityP,
                    });
                }
                if let Some(member) = placement.q {
                    extents.push(MemberRange {
                        member,
                        start_block: base_block,
                        block_count: stripe_blocks,
                        role: RangeRole::ParityQ,
                    });
                }
            }
        }

        Ok(RangePlan {
            lba,
            block_count,
            access,
            extents,
        })
    }

    /// Like [`Self::plan_range`], but reject a range beyond the geometry's
    /// logical capacity for the supplied per-member usable block count.
    pub fn plan_range_checked(
        &self,
        lba: u64,
        block_count: u64,
        access: AccessKind,
        member_blocks: u64,
    ) -> Result<RangePlan, GeometryError> {
        let capacity = self.usable_blocks(member_blocks)?;
        let end = lba
            .checked_add(block_count)
            .ok_or(GeometryError::ArithmeticOverflow)?;
        if end > capacity {
            return Err(GeometryError::RangeOutOfCapacity);
        }
        self.plan_range(lba, block_count, access)
    }
}
