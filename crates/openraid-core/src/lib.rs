#![no_std]
#![forbid(unsafe_code)]

//! Portable OpenRAID core.
//!
//! This crate currently implements the pure geometry, address-mapping, parity,
//! and stripe-recovery layer. It performs no I/O and has no operating-system
//! dependencies.

extern crate alloc;

pub mod gf;
pub mod parity;
pub mod types;

pub use gf::{GF_POLY, gf_inv, gf_mul, gf_pow};
pub use parity::{CodeError, RecoveredParityStripe, parity_p, parity_q};
pub use types::{
    BLOCK_SIZE, Geometry, GeometryError, LbaMapping, MAX_MEMBERS, MemberRole, ParityPlacement,
    RaidLevel,
};
