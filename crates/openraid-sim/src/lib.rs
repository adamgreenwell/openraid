//! Deterministic member-device simulation and fault injection for OpenRAID.
//!
//! The simulator models a member as a stable byte store plus a volatile write
//! cache. `flush` commits the cache; `crash` drops it, optionally tearing the
//! last pending write. Faults can be queued explicitly or sampled from a seeded
//! probability stream. See `specs/simulator.md` for the model.

pub mod disk;
pub mod faults;

pub use disk::{CacheMode, CrashOptions, SimDisk, SimError};
pub use faults::{Fault, FaultRates, SplitMix64};
