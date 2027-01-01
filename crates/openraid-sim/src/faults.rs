//! Deterministic pseudo-randomness and I/O fault selection.

/// One scripted or sampled I/O fault.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// A read error or write error, depending on the operation.
    Error,
    /// The operation times out without changing storage.
    Timeout,
    /// The member disappears; pending cache state is lost.
    Disappear,
    /// A write persists only a short prefix.
    ShortWrite(usize),
}

/// Seed and per-mille probabilities for generated faults.
///
/// A value of 0 disables that fault class. For writes, fault classes are
/// checked in this order: error, timeout, disappear, short write. For reads,
/// the short-write class is skipped. Sums above 1000 simply make later classes
/// unreachable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FaultRates {
    pub seed: u64,
    pub error_permille: u16,
    pub timeout_permille: u16,
    pub disappear_permille: u16,
    pub short_write_permille: u16,
}

/// SplitMix64 generator for reproducible fault streams and test workloads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    pub const fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut value = self.state;
        value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        value ^ (value >> 31)
    }

    pub fn bounded(&mut self, bound: u64) -> u64 {
        if bound == 0 {
            0
        } else {
            self.next_u64() % bound
        }
    }
}

pub(crate) fn draw_fault(
    rates: &FaultRates,
    rng: &mut SplitMix64,
    is_write: bool,
) -> Option<Fault> {
    if rates.error_permille == 0
        && rates.timeout_permille == 0
        && rates.disappear_permille == 0
        && (!is_write || rates.short_write_permille == 0)
    {
        return None;
    }
    let roll = rng.bounded(1000) as u32;
    let mut threshold = 0u32;

    threshold += u32::from(rates.error_permille);
    if roll < threshold {
        return Some(Fault::Error);
    }
    threshold += u32::from(rates.timeout_permille);
    if roll < threshold {
        return Some(Fault::Timeout);
    }
    threshold += u32::from(rates.disappear_permille);
    if roll < threshold {
        return Some(Fault::Disappear);
    }
    if is_write {
        threshold += u32::from(rates.short_write_permille);
        if roll < threshold {
            let short = 1 + (rng.bounded(7) as usize);
            return Some(Fault::ShortWrite(short));
        }
    }
    None
}
