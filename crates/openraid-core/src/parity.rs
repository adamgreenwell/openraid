//! P/Q parity generation and stripe recovery for parity RAID levels.

use alloc::vec;
use alloc::vec::Vec;

use crate::gf::{gf_inv, gf_mul, gf_pow};
use crate::types::{Geometry, GeometryError, RaidLevel};

/// Errors returned by the parity and recovery functions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodeError {
    Geometry(GeometryError),
    NoDataBlocks,
    DataBlockCountMismatch { expected: usize, actual: usize },
    BlockLengthMismatch { expected: usize, actual: usize },
    NotParityLevel,
    NotMirrorLevel,
    UnexpectedParity,
    TooManyErasures,
    CopyCountMismatch { expected: usize, actual: usize },
    MissingParity,
    EmptyStripe,
    Singular,
    TooManyDataBlocks,
}

impl From<GeometryError> for CodeError {
    fn from(value: GeometryError) -> Self {
        Self::Geometry(value)
    }
}

/// All data and parity blocks of a recovered stripe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveredParityStripe {
    /// Data blocks in logical slot order.
    pub data: Vec<Vec<u8>>,
    /// Recomputed P parity.
    pub p: Vec<u8>,
    /// Recomputed Q parity, for levels with two parity members.
    pub q: Option<Vec<u8>>,
}

fn coefficient(slot: usize) -> u8 {
    gf_pow(0x02, slot as u16)
}

fn note_len(expected: &mut Option<usize>, actual: usize) -> Result<(), CodeError> {
    match *expected {
        None => {
            *expected = Some(actual);
            Ok(())
        }
        Some(value) if value == actual => Ok(()),
        Some(value) => Err(CodeError::BlockLengthMismatch {
            expected: value,
            actual,
        }),
    }
}

fn validate_blocks(data_blocks: &[&[u8]], output_len: usize) -> Result<(), CodeError> {
    if data_blocks.is_empty() {
        return Err(CodeError::NoDataBlocks);
    }
    let expected = data_blocks[0].len();
    if output_len != expected {
        return Err(CodeError::BlockLengthMismatch {
            expected,
            actual: output_len,
        });
    }
    for block in data_blocks.iter().skip(1) {
        if block.len() != expected {
            return Err(CodeError::BlockLengthMismatch {
                expected,
                actual: block.len(),
            });
        }
    }
    Ok(())
}

fn xor_into(output: &mut [u8], input: &[u8]) {
    for (dst, src) in output.iter_mut().zip(input.iter()) {
        *dst ^= *src;
    }
}

fn xor_scaled_into(output: &mut [u8], input: &[u8], scale: u8) {
    for (dst, src) in output.iter_mut().zip(input.iter()) {
        *dst ^= gf_mul(scale, *src);
    }
}

/// P is the XOR of every data block in logical slot order.
pub fn parity_p(data_blocks: &[&[u8]], output: &mut [u8]) -> Result<(), CodeError> {
    validate_blocks(data_blocks, output.len())?;
    output.fill(0);
    for block in data_blocks {
        xor_into(output, block);
    }
    Ok(())
}

/// Q is the GF(2^8) weighted sum of data blocks with coefficients alpha^slot.
pub fn parity_q(data_blocks: &[&[u8]], output: &mut [u8]) -> Result<(), CodeError> {
    validate_blocks(data_blocks, output.len())?;
    if data_blocks.len() > 255 {
        return Err(CodeError::TooManyDataBlocks);
    }
    output.fill(0);
    for (slot, block) in data_blocks.iter().enumerate() {
        let scale = coefficient(slot);
        xor_scaled_into(output, block, scale);
    }
    Ok(())
}

impl Geometry {
    /// Recover one mirrored data block from its member copies.
    ///
    /// `copies` is in member order and must contain exactly
    /// [`Self::copies_per_data_block`] entries. Present copies must all have
    /// the same length. The first present copy is returned; a zero-length
    /// block is valid. If every copy is missing the block is unrecoverable and
    /// [`CodeError::TooManyErasures`] is returned.
    pub fn recover_mirror_block(&self, copies: &[Option<&[u8]>]) -> Result<Vec<u8>, CodeError> {
        if !matches!(self.level(), RaidLevel::Raid1 | RaidLevel::Raid10) {
            return Err(CodeError::NotMirrorLevel);
        }
        let expected = usize::from(self.copies_per_data_block());
        if copies.len() != expected {
            return Err(CodeError::CopyCountMismatch {
                expected,
                actual: copies.len(),
            });
        }
        let mut block_len: Option<usize> = None;
        for block in copies.iter().flatten() {
            note_len(&mut block_len, block.len())?;
        }
        block_len.ok_or(CodeError::TooManyErasures)?;
        let chosen = copies
            .iter()
            .flatten()
            .next()
            .ok_or(CodeError::TooManyErasures)?;
        Ok(chosen.to_vec())
    }

    /// Recover up to the permitted number of erased members in one parity
    /// stripe and return the complete data and parity blocks.
    ///
    /// `data_blocks` is in logical data-slot order; `None` marks a missing
    /// data block. `p` and `q` are the currently readable parity blocks.
    /// The number of missing members (data plus parity) must not exceed this
    /// geometry's parity count.
    pub fn recover_parity_stripe(
        &self,
        data_blocks: &[Option<&[u8]>],
        p: Option<&[u8]>,
        q: Option<&[u8]>,
    ) -> Result<RecoveredParityStripe, CodeError> {
        let parity_count = usize::from(self.parity_members());
        if parity_count == 0 {
            return Err(CodeError::NotParityLevel);
        }
        let data_count = usize::from(self.data_members());
        if data_blocks.len() != data_count {
            return Err(CodeError::DataBlockCountMismatch {
                expected: data_count,
                actual: data_blocks.len(),
            });
        }
        if parity_count == 1 && q.is_some() {
            return Err(CodeError::UnexpectedParity);
        }

        let mut block_len: Option<usize> = None;
        for block in data_blocks.iter().flatten() {
            note_len(&mut block_len, block.len())?;
        }
        if let Some(block) = p {
            note_len(&mut block_len, block.len())?;
        }
        if let Some(block) = q {
            note_len(&mut block_len, block.len())?;
        }
        let block_len = block_len.ok_or(CodeError::EmptyStripe)?;

        let mut missing = Vec::new();
        for (slot, block) in data_blocks.iter().enumerate() {
            if block.is_none() {
                missing.push(slot);
            }
        }
        let p_missing = if p.is_none() { 1 } else { 0 };
        let q_missing = if parity_count == 2 && q.is_none() {
            1
        } else {
            0
        };
        if missing.len() > parity_count || missing.len() + p_missing + q_missing > parity_count {
            return Err(CodeError::TooManyErasures);
        }

        let mut out_data: Vec<Vec<u8>> = Vec::with_capacity(data_count);
        for block in data_blocks {
            match block {
                Some(bytes) => out_data.push(bytes.to_vec()),
                None => out_data.push(vec![0u8; block_len]),
            }
        }

        match missing.len() {
            0 => {}
            1 => {
                let missing_slot = missing[0];
                if parity_count == 1 {
                    let p_block = p.ok_or(CodeError::MissingParity)?;
                    out_data[missing_slot].copy_from_slice(p_block);
                    for (slot, block) in data_blocks.iter().enumerate() {
                        if slot == missing_slot {
                            continue;
                        }
                        let block = block.ok_or(CodeError::TooManyErasures)?;
                        xor_into(&mut out_data[missing_slot], block);
                    }
                } else if let Some(p_block) = p {
                    out_data[missing_slot].copy_from_slice(p_block);
                    for (slot, block) in data_blocks.iter().enumerate() {
                        if slot == missing_slot {
                            continue;
                        }
                        let block = block.ok_or(CodeError::TooManyErasures)?;
                        xor_into(&mut out_data[missing_slot], block);
                    }
                } else if let Some(q_block) = q {
                    let mut accumulator = q_block.to_vec();
                    for (slot, block) in data_blocks.iter().enumerate() {
                        if slot == missing_slot {
                            continue;
                        }
                        let block = block.ok_or(CodeError::TooManyErasures)?;
                        xor_scaled_into(&mut accumulator, block, coefficient(slot));
                    }
                    let inverse = gf_inv(coefficient(missing_slot)).ok_or(CodeError::Singular)?;
                    for (output, value) in out_data[missing_slot].iter_mut().zip(accumulator.iter())
                    {
                        *output = gf_mul(inverse, *value);
                    }
                } else {
                    return Err(CodeError::MissingParity);
                }
            }
            2 => {
                let first = missing[0];
                let second = missing[1];
                let p_block = p.ok_or(CodeError::MissingParity)?;
                let q_block = q.ok_or(CodeError::MissingParity)?;
                let mut sum = p_block.to_vec();
                let mut weighted = q_block.to_vec();
                for (slot, block) in data_blocks.iter().enumerate() {
                    if slot == first || slot == second {
                        continue;
                    }
                    let block = block.ok_or(CodeError::TooManyErasures)?;
                    xor_into(&mut sum, block);
                    xor_scaled_into(&mut weighted, block, coefficient(slot));
                }
                let first_coefficient = coefficient(first);
                let denominator = first_coefficient ^ coefficient(second);
                let inverse = gf_inv(denominator).ok_or(CodeError::Singular)?;
                for index in 0..block_len {
                    let second_value = gf_mul(
                        inverse,
                        gf_mul(first_coefficient, sum[index]) ^ weighted[index],
                    );
                    out_data[second][index] = second_value;
                    out_data[first][index] = sum[index] ^ second_value;
                }
            }
            _ => return Err(CodeError::TooManyErasures),
        }

        let references: Vec<&[u8]> = out_data.iter().map(|block| block.as_slice()).collect();
        let mut p_output = vec![0u8; block_len];
        parity_p(&references, &mut p_output)?;
        let q_output = if parity_count == 2 {
            let mut value = vec![0u8; block_len];
            parity_q(&references, &mut value)?;
            Some(value)
        } else {
            None
        };

        Ok(RecoveredParityStripe {
            data: out_data,
            p: p_output,
            q: q_output,
        })
    }
}
