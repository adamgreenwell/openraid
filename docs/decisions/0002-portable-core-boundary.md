# ADR 0002: Portable core boundary and freestanding policy

**Status:** Accepted

**Owners:** core maintainers

## Context

OpenRAID needs one implementation of its on-disk format, mapping, parity, recovery, and state logic. The same logic is used by the simulator, the Linux userspace adapter, and the macOS and Windows storage adapters. Those environments have different allocation, threading, and panic rules.

## Decision

- The portable core is a Rust library with a restricted profile: `#![no_std]`, `alloc` where dynamic collections are required, and `#![forbid(unsafe_code)]`.
- The core performs no operating-system calls and holds no ambient global state. It receives data and caller-owned buffers and returns validated results or errors.
- Platform adapters own device discovery, I/O, memory, locking, request queues, and OS registration.
- A versioned C ABI will expose the core to platform shims through opaque handles and caller-owned buffers. Panics must not unwind across that boundary. The C ABI implementation is tracked separately and will be documented in its header and design note.
- On-disk integers are explicitly little-endian. Checksums, validation rules, and generation handling are specified under [`specs/`](../../specs/README.md).

## Consequences

- The core can be tested deterministically without a kernel or physical devices.
- Adapters cannot call host allocation or blocking APIs through the core; they must provide bounded inputs.
- The freestanding link into the macOS and Windows driver toolchains is still a Phase 0 feasibility spike. If it fails, the fallback is a small adapter written against the same vectors and C ABI contract, not a second storage engine.
- `forbid(unsafe_code)` applies to the core; the C ABI boundary will need a reviewed, documented exception if any unsafe is required there.

## Alternatives considered

| Alternative | Why it was not chosen |
| --- | --- |
| Separate implementations per platform | Duplicate storage logic would drift and multiply data-loss risk. |
| A C++ core shared by all platforms | Rust's ownership and testing model is a better fit for the parser and arithmetic core; the C ABI already permits non-Rust adapters. |
| A std-only user-space core | It would not link cleanly into the kernel adapters or demonstrate the freestanding constraint early. |

## Safety, security, and compatibility

- A `no_std` core with no unsafe code reduces the trusted computing base and makes parser fuzzing and Miri checks meaningful.
- Callers must bound ranges and buffers; planning a huge logical range can produce a correspondingly large extent list and is a caller-controlled cost.
- The C ABI version and layout will be a compatibility surface; changes require a new ABI version and updated smoke tests.

## Review items

- [ ] Implement the versioned C ABI and audit the boundary for unwinding, ownership, and allocation behavior.
- [ ] Run the freestanding link spike on the macOS and Windows driver toolchains when those lanes are available.

## References

- [`docs/02-openraid-architecture.md`](../02-openraid-architecture.md)
- [`crates/openraid-core/src/lib.rs`](../../crates/openraid-core/src/lib.rs)
- [`specs/odf-v1.md`](../../specs/odf-v1.md)
- [`specs/raid-semantics.md`](../../specs/raid-semantics.md)
