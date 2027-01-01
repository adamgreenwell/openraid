//! P/Q parity generation and stripe recovery for parity RAID levels.

#[cfg(feature = "alloc")]
use alloc::vec;
#[cfg(feature = "alloc")]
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
    OutputLengthMismatch { expected: usize, actual: usize },
    OutputLengthOverflow,
    MissingOutput,
}

impl From<GeometryError> for CodeError {
    fn from(value: GeometryError) -> Self {
        Self::Geometry(value)
    }
}

/// All data and parity blocks of a recovered stripe.
#[cfg(feature = "alloc")]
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
    #[cfg(feature = "alloc")]
    pub fn recover_mirror_block(&self, copies: &[Option<&[u8]>]) -> Result<Vec<u8>, CodeError> {
        let (block_len, chosen) = self.validate_mirror_copies(copies)?;
        let mut out = vec![0u8; block_len];
        out.copy_from_slice(copies[chosen].ok_or(CodeError::TooManyErasures)?);
        Ok(out)
    }

    /// Recover one mirrored data block into caller-owned storage.
    ///
    /// `out` must have exactly the length of the present copies; the returned
    /// value is that length. A zero-length block is valid. All present copies
    /// must have the same length.
    pub fn recover_mirror_block_into(
        &self,
        copies: &[Option<&[u8]>],
        out: &mut [u8],
    ) -> Result<usize, CodeError> {
        let (block_len, chosen) = self.validate_mirror_copies(copies)?;
        if out.len() != block_len {
            return Err(CodeError::OutputLengthMismatch {
                expected: block_len,
                actual: out.len(),
            });
        }
        out.copy_from_slice(copies[chosen].ok_or(CodeError::TooManyErasures)?);
        Ok(block_len)
    }

    fn validate_mirror_copies(
        &self,
        copies: &[Option<&[u8]>],
    ) -> Result<(usize, usize), CodeError> {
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
        let mut chosen: Option<usize> = None;
        for (index, block) in copies.iter().enumerate() {
            if let Some(block) = block {
                note_len(&mut block_len, block.len())?;
                if chosen.is_none() {
                    chosen = Some(index);
                }
            }
        }
        let block_len = block_len.ok_or(CodeError::TooManyErasures)?;
        let chosen = chosen.ok_or(CodeError::TooManyErasures)?;
        Ok((block_len, chosen))
    }

    /// Recover up to the permitted number of erased members in one parity
    /// stripe and return the complete data and parity blocks.
    ///
    /// `data_blocks` is in logical data-slot order; `None` marks a missing
    /// data block. `p` and `q` are the currently readable parity blocks.
    /// The number of missing members (data plus parity) must not exceed this
    /// geometry's parity count.
    #[cfg(feature = "alloc")]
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
        let total = data_count
            .checked_mul(block_len)
            .ok_or(CodeError::OutputLengthOverflow)?;
        let mut data_out = vec![0u8; total];
        let mut p_out = vec![0u8; block_len];
        let mut q_out = if parity_count == 2 {
            Some(vec![0u8; block_len])
        } else {
            None
        };
        self.recover_parity_stripe_into(
            data_blocks,
            p,
            q,
            block_len,
            &mut data_out,
            &mut p_out,
            q_out.as_deref_mut(),
        )?;
        let data = if block_len == 0 {
            vec![Vec::new(); data_count]
        } else {
            data_out
                .chunks_exact(block_len)
                .map(|chunk| chunk.to_vec())
                .collect()
        };
        Ok(RecoveredParityStripe {
            data,
            p: p_out,
            q: q_out,
        })
    }

    /// Recover one parity stripe into caller-owned buffers without allocating.
    ///
    /// `data_blocks` is in logical data-slot order with `None` for a missing
    /// block. `p` and `q` are readable parity blocks, or `None` if missing.
    /// `block_len` is the byte length of every block, including zero.
    /// `data_out` must be exactly `data_blocks.len() * block_len` bytes; P is
    /// written to `p_out`, and `q_out` must be `Some` for two-parity levels
    /// and `None` for one-parity levels. Output buffers must not overlap input
    /// buffers.
    ///
    /// Recovery never leaves partially recovered bytes as a successful result.
    /// This function allocates no memory and uses only the provided buffers.
    #[allow(clippy::too_many_arguments)]
    pub fn recover_parity_stripe_into(
        &self,
        data_blocks: &[Option<&[u8]>],
        p: Option<&[u8]>,
        q: Option<&[u8]>,
        block_len: usize,
        data_out: &mut [u8],
        p_out: &mut [u8],
        mut q_out: Option<&mut [u8]>,
    ) -> Result<(), CodeError> {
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
        for block in data_blocks.iter().flatten().copied().chain(p).chain(q) {
            if block.len() != block_len {
                return Err(CodeError::BlockLengthMismatch {
                    expected: block_len,
                    actual: block.len(),
                });
            }
        }
        let expected_data = data_count
            .checked_mul(block_len)
            .ok_or(CodeError::OutputLengthOverflow)?;
        if data_out.len() != expected_data {
            return Err(CodeError::OutputLengthMismatch {
                expected: expected_data,
                actual: data_out.len(),
            });
        }
        if p_out.len() != block_len {
            return Err(CodeError::OutputLengthMismatch {
                expected: block_len,
                actual: p_out.len(),
            });
        }
        if parity_count == 1 {
            if q_out.is_some() {
                return Err(CodeError::UnexpectedParity);
            }
        } else {
            match q_out.as_deref() {
                None => return Err(CodeError::MissingOutput),
                Some(buffer) if buffer.len() != block_len => {
                    return Err(CodeError::OutputLengthMismatch {
                        expected: block_len,
                        actual: buffer.len(),
                    });
                }
                Some(_) => {}
            }
        }

        let mut missing = [0usize; 2];
        let mut missing_count = 0usize;
        for (slot, block) in data_blocks.iter().enumerate() {
            if block.is_none() {
                if missing_count < missing.len() {
                    missing[missing_count] = slot;
                }
                missing_count += 1;
            }
        }
        let p_missing = usize::from(p.is_none());
        let q_missing = usize::from(parity_count == 2 && q.is_none());
        if missing_count > parity_count || missing_count + p_missing + q_missing > parity_count {
            return Err(CodeError::TooManyErasures);
        }

        for (slot, block) in data_blocks.iter().enumerate() {
            let start = slot * block_len;
            let target = &mut data_out[start..start + block_len];
            match block {
                Some(bytes) => target.copy_from_slice(bytes),
                None => target.fill(0),
            }
        }

        match missing_count {
            0 => {}
            1 => {
                let slot = missing[0];
                let start = slot * block_len;
                let target = &mut data_out[start..start + block_len];
                if let Some(p_block) = p {
                    target.copy_from_slice(p_block);
                    for (other, block) in data_blocks.iter().enumerate() {
                        if other == slot {
                            continue;
                        }
                        let block = block.ok_or(CodeError::TooManyErasures)?;
                        xor_into(target, block);
                    }
                } else if let Some(q_block) = q {
                    target.copy_from_slice(q_block);
                    for (other, block) in data_blocks.iter().enumerate() {
                        if other == slot {
                            continue;
                        }
                        let block = block.ok_or(CodeError::TooManyErasures)?;
                        xor_scaled_into(target, block, coefficient(other));
                    }
                    let inverse = gf_inv(coefficient(slot)).ok_or(CodeError::Singular)?;
                    for value in target.iter_mut() {
                        *value = gf_mul(inverse, *value);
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
                p_out.copy_from_slice(p_block);
                let q_buffer = q_out.as_deref_mut().ok_or(CodeError::MissingOutput)?;
                q_buffer.copy_from_slice(q_block);
                for (slot, block) in data_blocks.iter().enumerate() {
                    if slot == first || slot == second {
                        continue;
                    }
                    let block = block.ok_or(CodeError::TooManyErasures)?;
                    xor_into(p_out, block);
                    xor_scaled_into(q_buffer, block, coefficient(slot));
                }
                let first_coefficient = coefficient(first);
                let denominator = first_coefficient ^ coefficient(second);
                let inverse = gf_inv(denominator).ok_or(CodeError::Singular)?;
                let (before, rest) = data_out.split_at_mut(second * block_len);
                let (second_target, _after) = rest.split_at_mut(block_len);
                let first_target = &mut before[first * block_len..(first + 1) * block_len];
                for index in 0..block_len {
                    let second_value = gf_mul(
                        inverse,
                        gf_mul(first_coefficient, p_out[index]) ^ q_buffer[index],
                    );
                    second_target[index] = second_value;
                    first_target[index] = p_out[index] ^ second_value;
                }
            }
            _ => return Err(CodeError::TooManyErasures),
        }

        let mut references: [&[u8]; 255] = [&[]; 255];
        for (slot, reference) in references.iter_mut().take(data_count).enumerate() {
            let start = slot * block_len;
            *reference = &data_out[start..start + block_len];
        }
        let refs = &references[..data_count];
        parity_p(refs, p_out)?;
        if parity_count == 2 {
            let q_buffer = q_out.ok_or(CodeError::MissingOutput)?;
            parity_q(refs, q_buffer)?;
        }
        Ok(())
    }
}
