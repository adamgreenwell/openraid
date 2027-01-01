#![no_std]
#![deny(unsafe_op_in_unsafe_fn)]
#![allow(clippy::missing_safety_doc)]

//! Freestanding static library for C consumers.
//!
//! This wrapper compiles the same ABI implementation as the `openraid-ffi`
//! rlib, but with no allocator and with a parking panic handler. Build the
//! release profile so panics abort at the compiler level.

#[path = "../../src/abi.rs"]
mod abi;

pub use abi::*;

/// The precompiled core library references the personality routine even
/// though release builds abort on panic. Provide a no-op symbol so a
/// freestanding C link does not need the Rust unwinder.
#[unsafe(no_mangle)]
pub extern "C" fn rust_eh_personality() {}

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo) -> ! {
    loop {
        core::hint::spin_loop();
    }
}
