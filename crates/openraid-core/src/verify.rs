//! Read-only scrub and consistency verification over a member data-area reader.
//!
//! Verification never repairs, rewrites, or chooses between conflicting
//! copies. It reports what was read, what could not be read, and where
//! redundancy disagrees.

use alloc::vec;
use alloc::vec::Vec;

use crate::parity::{CodeError, parity_p, parity_q};
use crate::types::{Geometry, GeometryError, MemberRole, RaidLevel};

/// Read access to member data blocks in data-area-relative block addresses.
///
/// Adapters add the member's ODF `data_start_block` (16 for ODF v1) when
/// translating to an absolute device offset. A read must fail rather than
/// return a short or partially filled buffer.
pub trait DataAreaReader {
    type Error;

    /// Read `out.len()` bytes starting at data-area-relative block
    /// `start_block` from `member`. `out.len()` is a multiple of
    /// 4096 bytes. Returning `Ok` with fewer bytes than requested is not
    /// allowed.
    fn read_blocks(
        &mut self,
        member: u16,
        start_block: u64,
        out: &mut [u8],
    ) -> Result<(), Self::Error>;
}

/// Which parity block a mismatch refers to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParityKind {
    P,
    Q,
}

impl ParityKind {
    pub const fn name(self) -> &'static str {
        match self {
            Self::P => "P",
            Self::Q => "Q",
        }
    }
}

/// Why a stripe could not be fully verified.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnverifiedReason {
    /// At least one data member could not be read.
    MissingData,
    /// A parity member could not be read while all data was present.
    MissingParity,
    /// A mirror data slot had fewer than two readable copies.
    MissingCopy,
}

/// One scrub finding. Findings are evidence; none of them selects a winner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScrubIssue {
    /// A member read failed at a data-area-relative block.
    ReadFailed {
        stripe: u64,
        member: u16,
        start_block: u64,
    },
    /// Present mirror copies of one data slot do not all agree.
    MirrorMismatch {
        stripe: u64,
        data_slot: u16,
        /// Every readable copy of the slot. The report does not declare any
        /// one of them correct.
        present_members: Vec<u16>,
    },
    /// Stored parity does not match parity recomputed from the readable data.
    ParityMismatch {
        stripe: u64,
        parity: ParityKind,
        member: u16,
    },
    /// Verification of this stripe was incomplete for a stated reason.
    Unverified {
        stripe: u64,
        reason: UnverifiedReason,
    },
}

impl ScrubIssue {
    pub const fn stripe(&self) -> u64 {
        match self {
            Self::ReadFailed { stripe, .. }
            | Self::MirrorMismatch { stripe, .. }
            | Self::ParityMismatch { stripe, .. }
            | Self::Unverified { stripe, .. } => *stripe,
        }
    }
}

/// Errors that prevent a scrub from starting or completing its bookkeeping.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrubError {
    /// The member data area cannot hold even one complete stripe unit.
    NoCompleteStripe,
    ArithmeticOverflow,
    Geometry(GeometryError),
    Parity(CodeError),
}

/// Result of a read-only volume scrub.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScrubReport {
    pub geometry: Geometry,
    pub stripes_scanned: u64,
    pub clean_stripes: u64,
    pub mismatched_stripes: u64,
    pub incomplete_stripes: u64,
    pub issues: Vec<ScrubIssue>,
}

impl ScrubReport {
    /// True only when every required read succeeded and every redundancy check
    /// agreed.
    pub fn is_clean(&self) -> bool {
        self.issues.is_empty()
    }

    /// True when any mirror or parity mismatch was observed.
    pub fn has_mismatch(&self) -> bool {
        self.mismatched_stripes > 0
    }

    /// True when the scan could not verify some stripe because a read failed
    /// or not enough copies were available.
    pub fn is_incomplete(&self) -> bool {
        self.incomplete_stripes > 0
    }
}

/// Scan every complete stripe of the volume and verify its redundancy.
///
/// `data_blocks_per_member` is the usable data-area size per member in
/// 4096-byte blocks (for ODF v1, `member_blocks - 32`). For parity levels the
/// function reads every data and parity block; for mirrors it reads every
/// copy; for non-RAID and RAID 0 it checks that every data block is readable.
///
/// The reader is never asked to write. A failed read is reported as
/// [`ScrubIssue::ReadFailed`]; an unavailable comparison is reported as
/// [`ScrubIssue::Unverified`]; a disagreement is reported as
/// [`ScrubIssue::MirrorMismatch`] or [`ScrubIssue::ParityMismatch`], with no
/// claim about which copy is correct.
pub fn scrub_volume<R: DataAreaReader>(
    geometry: &Geometry,
    data_blocks_per_member: u64,
    reader: &mut R,
) -> Result<ScrubReport, ScrubError> {
    let stripe_blocks = u64::from(geometry.stripe_blocks());
    let stripes = data_blocks_per_member / stripe_blocks;
    if stripes == 0 {
        return Err(ScrubError::NoCompleteStripe);
    }
    let stripe_bytes =
        usize::try_from(geometry.stripe_bytes()).map_err(|_| ScrubError::ArithmeticOverflow)?;
    let members = usize::from(geometry.members());
    let data_members = usize::from(geometry.data_members());
    let parity_members = usize::from(geometry.parity_members());
    let mirror = matches!(geometry.level(), RaidLevel::Raid1 | RaidLevel::Raid10);

    let mut buffers: Vec<Vec<u8>> = (0..members).map(|_| vec![0u8; stripe_bytes]).collect();
    let mut report = ScrubReport {
        geometry: *geometry,
        stripes_scanned: stripes,
        clean_stripes: 0,
        mismatched_stripes: 0,
        incomplete_stripes: 0,
        issues: Vec::new(),
    };

    for stripe in 0..stripes {
        let start_block = stripe
            .checked_mul(stripe_blocks)
            .ok_or(ScrubError::ArithmeticOverflow)?;
        let mut present = vec![false; members];
        let mut stripe_has_mismatch = false;
        let mut stripe_has_incomplete = false;

        for member in 0..members {
            match reader.read_blocks(member as u16, start_block, &mut buffers[member]) {
                Ok(()) => present[member] = true,
                Err(_) => {
                    report.issues.push(ScrubIssue::ReadFailed {
                        stripe,
                        member: member as u16,
                        start_block,
                    });
                    stripe_has_incomplete = true;
                }
            }
        }

        if parity_members > 0 {
            let mut data_slots: Vec<Option<&[u8]>> = vec![None; data_members];
            let mut p_slot: Option<(u16, &[u8])> = None;
            let mut q_slot: Option<(u16, &[u8])> = None;
            for member in 0..members {
                if !present[member] {
                    continue;
                }
                let role = geometry
                    .member_role(stripe, member as u16)
                    .map_err(ScrubError::Geometry)?;
                match role {
                    MemberRole::Data(slot) => {
                        data_slots[usize::from(slot)] = Some(buffers[member].as_slice());
                    }
                    MemberRole::ParityP => {
                        p_slot = Some((member as u16, buffers[member].as_slice()));
                    }
                    MemberRole::ParityQ => {
                        q_slot = Some((member as u16, buffers[member].as_slice()));
                    }
                }
            }

            if data_slots.iter().any(Option::is_none) {
                report.issues.push(ScrubIssue::Unverified {
                    stripe,
                    reason: UnverifiedReason::MissingData,
                });
                stripe_has_incomplete = true;
            } else {
                let refs: Vec<&[u8]> = data_slots.iter().filter_map(|slot| *slot).collect();
                if let Some((member, stored_p)) = p_slot {
                    let mut expected = vec![0u8; stripe_bytes];
                    parity_p(&refs, &mut expected).map_err(ScrubError::Parity)?;
                    if expected.as_slice() != stored_p {
                        report.issues.push(ScrubIssue::ParityMismatch {
                            stripe,
                            parity: ParityKind::P,
                            member,
                        });
                        stripe_has_mismatch = true;
                    }
                } else {
                    report.issues.push(ScrubIssue::Unverified {
                        stripe,
                        reason: UnverifiedReason::MissingParity,
                    });
                    stripe_has_incomplete = true;
                }
                if parity_members == 2 {
                    if let Some((member, stored_q)) = q_slot {
                        let mut expected = vec![0u8; stripe_bytes];
                        parity_q(&refs, &mut expected).map_err(ScrubError::Parity)?;
                        if expected.as_slice() != stored_q {
                            report.issues.push(ScrubIssue::ParityMismatch {
                                stripe,
                                parity: ParityKind::Q,
                                member,
                            });
                            stripe_has_mismatch = true;
                        }
                    } else {
                        report.issues.push(ScrubIssue::Unverified {
                            stripe,
                            reason: UnverifiedReason::MissingParity,
                        });
                        stripe_has_incomplete = true;
                    }
                }
            }
        } else if mirror {
            for slot in 0..data_members {
                let mut copies: Vec<(u16, &[u8])> = Vec::new();
                for member in 0..members {
                    if !present[member] {
                        continue;
                    }
                    match geometry
                        .member_role(stripe, member as u16)
                        .map_err(ScrubError::Geometry)?
                    {
                        MemberRole::Data(data_slot) if usize::from(data_slot) == slot => {
                            copies.push((member as u16, buffers[member].as_slice()));
                        }
                        _ => {}
                    }
                }
                if copies.len() < 2 {
                    report.issues.push(ScrubIssue::Unverified {
                        stripe,
                        reason: UnverifiedReason::MissingCopy,
                    });
                    stripe_has_incomplete = true;
                } else {
                    let first = copies[0].1;
                    let agrees = copies.iter().all(|(_, copy)| *copy == first);
                    if !agrees {
                        report.issues.push(ScrubIssue::MirrorMismatch {
                            stripe,
                            data_slot: slot as u16,
                            present_members: copies.iter().map(|(member, _)| *member).collect(),
                        });
                        stripe_has_mismatch = true;
                    }
                }
            }
        }

        if stripe_has_mismatch {
            report.mismatched_stripes += 1;
        } else if stripe_has_incomplete {
            report.incomplete_stripes += 1;
        } else {
            report.clean_stripes += 1;
        }
    }

    debug_assert_eq!(
        report.clean_stripes + report.mismatched_stripes + report.incomplete_stripes,
        report.stripes_scanned
    );
    Ok(report)
}
