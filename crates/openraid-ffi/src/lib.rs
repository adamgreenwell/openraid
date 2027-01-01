#![no_std]
#![deny(unsafe_op_in_unsafe_fn)]
#![allow(clippy::missing_safety_doc)]

//! Freestanding C ABI for the portable OpenRAID core.
//!
//! The implementation lives in `abi.rs` so the freestanding static-library
//! wrapper can include the same source without linking a second copy of the
//! `#[no_mangle]` exports. See `include/openraid.h` and `docs/c-abi.md`.

mod abi;

pub use abi::*;
