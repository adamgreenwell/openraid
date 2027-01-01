//! Simulated member disk with a volatile cache and crash model.

use core::cmp;
use std::collections::VecDeque;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::faults::{Fault, FaultRates, SplitMix64, draw_fault};

/// How a simulated write reaches the stable store.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheMode {
    /// Writes are acknowledged into a volatile cache and become stable only on
    /// [`SimDisk::flush`] or a write-through transition.
    WriteBack,
    /// Writes update the stable store immediately.
    WriteThrough,
}

/// Optional damage applied when a simulated power loss occurs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CrashOptions {
    /// If set, commit only this many leading bytes of the most recent pending
    /// write and drop the rest of the cache. `None` drops all pending writes.
    pub torn_write_bytes: Option<usize>,
}

impl CrashOptions {
    pub const fn drop_cache() -> Self {
        Self {
            torn_write_bytes: None,
        }
    }

    pub const fn torn_write(bytes: usize) -> Self {
        Self {
            torn_write_bytes: Some(bytes),
        }
    }
}

/// Errors produced by a simulated device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SimError {
    InvalidGeometry,
    OutOfBounds,
    Disappeared,
    ReadError,
    WriteError,
    Timeout,
    Io(io::ErrorKind),
}

impl fmt::Display for SimError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidGeometry => formatter.write_str("invalid simulated geometry"),
            Self::OutOfBounds => formatter.write_str("simulated I/O out of bounds"),
            Self::Disappeared => formatter.write_str("simulated member is not present"),
            Self::ReadError => formatter.write_str("simulated read error"),
            Self::WriteError => formatter.write_str("simulated write error"),
            Self::Timeout => formatter.write_str("simulated I/O timeout"),
            Self::Io(kind) => write!(formatter, "simulated file I/O error: {kind:?}"),
        }
    }
}

impl std::error::Error for SimError {}

fn from_io(error: io::Error) -> SimError {
    SimError::Io(error.kind())
}

#[derive(Debug, Clone)]
struct PendingWrite {
    offset: usize,
    data: Vec<u8>,
}

/// A deterministic in-memory or file-backed member device.
///
/// Reads see the stable store overlaid with pending writes. A crash drops the
/// pending cache and marks the member absent; [`Self::power_on`] returns it to
/// service with the stable bytes. File-backed disks persist their stable bytes
/// on flush and crash, so [`Self::open_file`] observes the same state.
#[derive(Debug, Clone)]
pub struct SimDisk {
    stable: Vec<u8>,
    pending: Vec<PendingWrite>,
    block_size: usize,
    block_count: usize,
    present: bool,
    cache_mode: CacheMode,
    path: Option<PathBuf>,
    rng: SplitMix64,
    rates: FaultRates,
    read_faults: VecDeque<Fault>,
    write_faults: VecDeque<Fault>,
    injected_faults: usize,
}

impl SimDisk {
    fn checked_total(block_count: usize, block_size: usize) -> Result<usize, SimError> {
        if block_count == 0 || block_size == 0 {
            return Err(SimError::InvalidGeometry);
        }
        block_count
            .checked_mul(block_size)
            .ok_or(SimError::InvalidGeometry)
    }

    /// Create a zero-filled memory-backed disk.
    pub fn new_memory(block_count: usize, block_size: usize) -> Result<Self, SimError> {
        let total = Self::checked_total(block_count, block_size)?;
        Ok(Self {
            stable: vec![0u8; total],
            pending: Vec::new(),
            block_size,
            block_count,
            present: true,
            cache_mode: CacheMode::WriteBack,
            path: None,
            rng: SplitMix64::new(0),
            rates: FaultRates::default(),
            read_faults: VecDeque::new(),
            write_faults: VecDeque::new(),
            injected_faults: 0,
        })
    }

    /// Create or truncate a zero-filled file-backed disk.
    pub fn new_file(
        path: impl AsRef<Path>,
        block_count: usize,
        block_size: usize,
    ) -> Result<Self, SimError> {
        let mut disk = Self::new_memory(block_count, block_size)?;
        disk.path = Some(path.as_ref().to_path_buf());
        disk.persist_stable()?;
        Ok(disk)
    }

    /// Open an existing file-backed disk at its stable contents.
    pub fn open_file(path: impl AsRef<Path>, block_size: usize) -> Result<Self, SimError> {
        if block_size == 0 {
            return Err(SimError::InvalidGeometry);
        }
        let bytes = fs::read(path.as_ref()).map_err(from_io)?;
        if bytes.is_empty() || !bytes.len().is_multiple_of(block_size) {
            return Err(SimError::InvalidGeometry);
        }
        let block_count = bytes.len() / block_size;
        Ok(Self {
            stable: bytes,
            pending: Vec::new(),
            block_size,
            block_count,
            present: true,
            cache_mode: CacheMode::WriteBack,
            path: Some(path.as_ref().to_path_buf()),
            rng: SplitMix64::new(0),
            rates: FaultRates::default(),
            read_faults: VecDeque::new(),
            write_faults: VecDeque::new(),
            injected_faults: 0,
        })
    }

    pub const fn block_size(&self) -> usize {
        self.block_size
    }

    pub const fn block_count(&self) -> usize {
        self.block_count
    }

    pub const fn total_bytes(&self) -> usize {
        self.stable.len()
    }

    pub const fn is_present(&self) -> bool {
        self.present
    }

    pub const fn cache_mode(&self) -> CacheMode {
        self.cache_mode
    }

    pub fn set_cache_mode(&mut self, mode: CacheMode) {
        self.cache_mode = mode;
    }

    pub fn set_fault_rates(&mut self, rates: FaultRates) {
        self.rates = rates;
        self.rng = SplitMix64::new(rates.seed);
    }

    pub fn schedule_read_fault(&mut self, fault: Fault) {
        self.read_faults.push_back(fault);
    }

    pub fn schedule_write_fault(&mut self, fault: Fault) {
        self.write_faults.push_back(fault);
    }

    pub const fn pending_write_count(&self) -> usize {
        self.pending.len()
    }

    pub const fn injected_fault_count(&self) -> usize {
        self.injected_faults
    }

    fn next_fault(&mut self, is_write: bool) -> Option<Fault> {
        let queued = if is_write {
            self.write_faults.pop_front()
        } else {
            self.read_faults.pop_front()
        };
        if let Some(fault) = queued {
            self.injected_faults += 1;
            return Some(fault);
        }
        let sampled = draw_fault(&self.rates, &mut self.rng, is_write);
        if sampled.is_some() {
            self.injected_faults += 1;
        }
        sampled
    }

    fn validate_range(&self, offset: usize, length: usize) -> Result<(), SimError> {
        let end = offset.checked_add(length).ok_or(SimError::OutOfBounds)?;
        if end > self.stable.len() {
            Err(SimError::OutOfBounds)
        } else {
            Ok(())
        }
    }

    fn apply_write(&mut self, offset: usize, data: &[u8]) {
        if data.is_empty() {
            return;
        }
        match self.cache_mode {
            CacheMode::WriteThrough => {
                self.stable[offset..offset + data.len()].copy_from_slice(data);
            }
            CacheMode::WriteBack => self.pending.push(PendingWrite {
                offset,
                data: data.to_vec(),
            }),
        }
    }

    fn overlay_pending(&self, offset: usize, output: &mut [u8]) {
        let read_end = offset + output.len();
        for write in &self.pending {
            let write_end = write.offset + write.data.len();
            if write_end <= offset || write.offset >= read_end {
                continue;
            }
            let start = cmp::max(offset, write.offset);
            let end = cmp::min(read_end, write_end);
            let count = end - start;
            output[start - offset..start - offset + count]
                .copy_from_slice(&write.data[start - write.offset..start - write.offset + count]);
        }
    }

    fn commit_pending(&mut self) {
        let pending = core::mem::take(&mut self.pending);
        for write in pending {
            let end = write.offset + write.data.len();
            self.stable[write.offset..end].copy_from_slice(&write.data);
        }
    }

    fn persist_stable(&self) -> Result<(), SimError> {
        if let Some(path) = &self.path {
            let mut file = File::create(path).map_err(from_io)?;
            file.write_all(&self.stable).map_err(from_io)?;
            file.sync_all().map_err(from_io)?;
        }
        Ok(())
    }

    /// Read bytes, observing pending writes overlaid on the stable store.
    pub fn read(&mut self, offset: usize, length: usize) -> Result<Vec<u8>, SimError> {
        if !self.present {
            return Err(SimError::Disappeared);
        }
        self.validate_range(offset, length)?;
        if length == 0 {
            return Ok(Vec::new());
        }
        if let Some(fault) = self.next_fault(false) {
            match fault {
                Fault::Error => return Err(SimError::ReadError),
                Fault::Timeout => return Err(SimError::Timeout),
                Fault::Disappear => {
                    self.present = false;
                    self.pending.clear();
                    return Err(SimError::Disappeared);
                }
                Fault::ShortWrite(_) => return Err(SimError::ReadError),
            }
        }
        let mut output = self.stable[offset..offset + length].to_vec();
        self.overlay_pending(offset, &mut output);
        Ok(output)
    }

    /// Write bytes and return the number accepted.
    ///
    /// A short-write fault returns `Ok(n)` with `n < data.len()`. Callers must
    /// treat that as a failed request.
    pub fn write(&mut self, offset: usize, data: &[u8]) -> Result<usize, SimError> {
        if !self.present {
            return Err(SimError::Disappeared);
        }
        self.validate_range(offset, data.len())?;
        if data.is_empty() {
            return Ok(0);
        }
        let mut accepted = data.len();
        if let Some(fault) = self.next_fault(true) {
            match fault {
                Fault::Error => return Err(SimError::WriteError),
                Fault::Timeout => return Err(SimError::Timeout),
                Fault::Disappear => {
                    self.present = false;
                    self.pending.clear();
                    return Err(SimError::Disappeared);
                }
                Fault::ShortWrite(bytes) => {
                    accepted = cmp::min(bytes, data.len() - 1);
                }
            }
        }
        if accepted > 0 {
            self.apply_write(offset, &data[..accepted]);
        }
        Ok(accepted)
    }

    /// Make pending writes durable and synchronize a file-backed disk.
    pub fn flush(&mut self) -> Result<(), SimError> {
        if !self.present {
            return Err(SimError::Disappeared);
        }
        self.commit_pending();
        self.persist_stable()
    }

    /// Simulate power loss. Pending writes are discarded, except that the
    /// requested torn write commits a prefix of the most recent pending write.
    /// The member is left absent until [`Self::power_on`].
    pub fn crash(&mut self, options: CrashOptions) -> Result<(), SimError> {
        if !self.present {
            return Err(SimError::Disappeared);
        }
        if let Some(bytes) = options.torn_write_bytes
            && let Some(write) = self.pending.pop()
        {
            let committed = cmp::min(bytes, write.data.len());
            if committed > 0 {
                let end = write.offset + committed;
                self.stable[write.offset..end].copy_from_slice(&write.data[..committed]);
            }
        }
        self.pending.clear();
        self.present = false;
        self.persist_stable()
    }

    /// Simulate hard removal without explicitly modeling a torn write.
    pub fn power_off(&mut self) {
        self.present = false;
        self.pending.clear();
    }

    /// Return a crashed or removed member to service with its stable bytes.
    pub fn power_on(&mut self) {
        self.present = true;
    }
}
