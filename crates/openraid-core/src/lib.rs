#![no_std]
#![forbid(unsafe_code)]

//! Portable OpenRAID core.
//!
//! This crate currently implements the pure geometry, address-mapping, parity,
//! and stripe-recovery layer. It performs no I/O and has no operating-system
//! dependencies.

extern crate alloc;

pub mod crc32c;
pub mod format;
pub mod gf;
pub mod parity;
pub mod plan;
pub mod state;
pub mod types;

pub use crc32c::{CRC32C_POLY, crc32c};
pub use format::{
    COPY_PUBLISH_ORDER, CopySetError, DATA_START_BLOCK, FORMAT_VERSION_MAJOR, FORMAT_VERSION_MINOR,
    FormatError, HEAD_RESERVED_BLOCKS, MAGIC, MIN_MEMBER_BLOCKS, SUPERBLOCK_COPIES,
    SUPERBLOCK_SIZE, Superblock, SuperblockSelection, TAIL_RESERVED_BLOCKS, copy_block,
    select_superblock,
};
pub use gf::{GF_POLY, gf_inv, gf_mul, gf_pow};
pub use parity::{CodeError, RecoveredParityStripe, parity_p, parity_q};
pub use plan::{AccessKind, MemberRange, RangePlan, RangeRole};
pub use state::{
    ArrayEvent, ArrayMachine, ArrayPhase, ImportEvidence, ImportProblem, ImportVerdict,
    MemberState, StateError, WriteAccess, evaluate_import,
};
pub use types::{
    BLOCK_SIZE, Geometry, GeometryError, LbaMapping, MAX_MEMBERS, MemberRole, ParityPlacement,
    RaidLevel,
};
