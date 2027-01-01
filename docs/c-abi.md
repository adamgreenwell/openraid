# OpenRAID C ABI v1.0

**Status:** implemented for the allocation-free portion of the portable core. Header: [`crates/openraid-ffi/include/openraid.h`](../crates/openraid-ffi/include/openraid.h). Rust implementation: [`crates/openraid-ffi/src/abi.rs`](../crates/openraid-ffi/src/abi.rs). Freestanding static library wrapper: [`crates/openraid-ffi/static`](../crates/openraid-ffi/static/src/lib.rs).

The C ABI is the small, auditable boundary between the portable core and platform adapters. It is a separate workspace from the main Rust workspace because the main core enables `alloc` while this boundary is built without an allocator.

## Design contract

- **No ambient allocation.** The ABI never allocates. Handles live in caller-provided storage and every data buffer is caller-owned. The `openraid-ffi` build uses `openraid-core` with its default `alloc` feature disabled.
- **No operating-system calls.** Geometry, mapping, parity, recovery, CRC, and ODF superblock operations are pure computations over caller memory.
- **Opaque handles.** `openraid_geometry` and `openraid_superblock` are opaque pointer handles backed by caller storage. Callers size and align storage using the `*_storage_size()`/`*_storage_alignment()` functions or the `OPENRAID_*_STORAGE_BYTES`/`*_ALIGNMENT` macros.
- **Caller-owned buffers.** Inputs are `const` pointers plus explicit lengths/counts; outputs are writable caller buffers. The library retains no pointers after a call.
- **No unwinding.** The header and implementation are `extern "C"`. Release builds use `panic = "abort"`. The freestanding static library supplies a parking panic handler and a no-op `rust_eh_personality` symbol because the precompiled core references the personality routine; a panic never unwinds into C. The `openraid-ffi` implementation itself avoids panicking operations on the contract paths.
- **No global mutable state.** Functions are synchronous, reentrant across disjoint handles/buffers, and have no callbacks or threads.

The portable core remains `#![forbid(unsafe_code)]`. The FFI crate confines `unsafe` to null/alignment/length checks and conversion of validated pointers to slices; an invalid pointer that did not come from the contract cannot be made safe by checking it. Callers must uphold the pointer and lifetime rules in the header.

## Versioning and compatibility

`openraid_abi_version()` returns `(major << 16) | minor`. ABI v1.0 is `0x00010000`.

- A compatible addition (new function or new value-only field with a documented size rule) increments the minor version.
- Changing a function signature, a struct field layout, an error-code meaning, or handle storage requirements requires a new major version.
- `OPENRAID_*_STORAGE_BYTES` and `*_ALIGNMENT` in the header are upper bounds for v1 storage. The runtime size/alignment functions return the exact values for the current toolchain; compiled tests assert the actual Rust sizes fit those bounds.
- `openraid_superblock_info` is a fixed value struct for ABI v1. A future field addition uses a new ABI major version unless a size-negotiated struct is introduced first.
- The level codes and role kinds are stable for v1 and match ODF v1.

Header, implementation, C smoke test, and documentation change together in the same pull request.

## Handles and ownership

`openraid_geometry_init` and `openraid_superblock_init` / `openraid_superblock_decode` write a single value into caller storage and return a pointer to it. Requirements:

1. Storage must be at least the runtime size and aligned to at least the runtime alignment.
2. The handle is valid until the caller overwrites or frees that storage. The library never frees it.
3. A handle is immutable after creation and may be shared read-only across threads. The caller must not initialize two handles over the same storage or write to storage while another thread reads the handle.
4. Passing a null, misaligned, or stale pointer is outside the contract and returns `OPENRAID_ERR_INVALID_ARGUMENT` only for the checks that can detect it.

## Buffers and missing data

- A `NULL` entry in a data-block or mirror-copy pointer array means **missing**.
- A present zero-length block must still use a non-null pointer.
- For data output buffers, the required size is explicit: `data_members() * block_len` for parity recovery, `block_len` for mirror recovery and P/Q generation, and `4096` for superblocks.
- `q_out` must be non-null for two-parity levels, including when `block_len` is zero, and must be `NULL` for one-parity levels.
- Output buffers must not overlap input buffers.
- On error, an output buffer may contain partial scratch data; the return status is the only indication of success. Never use an output after a non-`OPENRAID_OK` status.

Geometry mapping and `openraid_geometry_member_block` return data-area-relative block addresses, matching the portable core. For ODF v1, the adapter adds the member's `data_start_block` (16) before issuing absolute device I/O.

## Error codes

All fallible functions return `openraid_status` (`int32_t`). `OPENRAID_OK` is zero. `openraid_status_name()` returns a static ASCII string for diagnostics and is safe for null/unknown inputs (it returns `"unknown"`).

| Code | Header name | Meaning |
| ---: | --- | --- |
| 0 | `OPENRAID_OK` | Success |
| 1 | `OPENRAID_ERR_INVALID_ARGUMENT` | Null/unaligned/short storage or pointer, invalid count, wrong superblock input length, or invalid parity input count |
| 2 | `OPENRAID_ERR_INVALID_GEOMETRY` | Invalid RAID level code, member count, stripe width, data slot, or member index |
| 3 | `OPENRAID_ERR_ARITHMETIC_OVERFLOW` | Capacity arithmetic or output length overflow |
| 4 | `OPENRAID_ERR_OUT_OF_RANGE` | A checked range exceeds usable capacity (reserved for future range-plan functions) |
| 5 | `OPENRAID_ERR_BLOCK_LENGTH` | Present blocks disagree with the stated `block_len` |
| 6 | `OPENRAID_ERR_TOO_MANY_ERASURES` | More missing members than the level can recover, including all mirror copies missing |
| 7 | `OPENRAID_ERR_INVALID_METADATA` | Superblock failed format validation (checksum, magic, version, identity, bounds, flags, reserved bytes) |
| 8 | `OPENRAID_ERR_BUFFER_TOO_SMALL` | Copy output capacity is below `copies_per_data_block()` |
| 9 | `OPENRAID_ERR_UNSUPPORTED` | Operation is not valid for this geometry (non-parity recovery, non-mirror recovery, unexpected parity argument) |
| 10 | `OPENRAID_ERR_COUNT_MISMATCH` | Internal/core data-block count does not match geometry (defensive) |
| 11 | `OPENRAID_ERR_COPY_COUNT` | Mirror copy count does not match geometry (defensive) |
| 12 | `OPENRAID_ERR_MISSING_PARITY` | Required parity was absent or no stripe data was available |
| 13 | `OPENRAID_ERR_OUTPUT_LENGTH` | Caller output length does not match the required size (defensive for this ABI) |
| 14 | `OPENRAID_ERR_MISSING_OUTPUT` | A two-parity recovery was called with a null `q_out` |
| 15 | `OPENRAID_ERR_NO_VALID_COPIES` | `openraid_select_superblock` found no decodable copy |
| 16 | `OPENRAID_ERR_COPY_SET_CONFLICT` | Duplicate copy id, misplaced copy id, or conflicting identity/geometry between valid copies |
| 17 | `OPENRAID_ERR_INTERNAL` | Internal invariant failure (for example a singular recovery coefficient) |

Format errors map to `OPENRAID_ERR_INVALID_METADATA` except a wrong input block length, which maps to `OPENRAID_ERR_INVALID_ARGUMENT`.

## Function groups

The header is the authoritative signature list. In summary:

- **Version/diagnostics:** `openraid_abi_version`, `openraid_status_name`, storage size/alignment queries.
- **Geometry:** `openraid_geometry_init`; level, member, stripe, payload, copy, and capacity getters; `openraid_geometry_map_lba`; `openraid_geometry_member_block`; `openraid_geometry_data_copies`; `openraid_geometry_parity_placement`; `openraid_geometry_member_role`.
- **Parity:** `openraid_parity_p`, `openraid_parity_q`.
- **Recovery:** `openraid_recover_mirror_block`, `openraid_recover_parity_stripe` (both write into caller buffers without allocating).
- **CRC:** `openraid_crc32c`.
- **ODF:** `openraid_superblock_init`, `openraid_superblock_decode`, `openraid_superblock_encode`, `openraid_superblock_get_info`, `openraid_select_superblock`.

### Not exposed in ABI v1

Range planning (`Geometry::plan_range*`) and the array state machine currently return dynamic collections/events and are not part of this allocation-free boundary. Adapters that need them either link the Rust core directly or wait for caller-workspace variants in a later ABI minor/major. The write-intent journal codec and recovery driver are also not implemented yet. This keeps v1 small and honest about what the freestanding library provides.

## Threading expectations

- No global state, locks, or callbacks are used.
- Calls with disjoint handles and buffers are independent and may run concurrently.
- Handles are immutable after initialization and may be read concurrently.
- Callers must synchronize access to any buffer or storage they mutate themselves.
- Functions perform no I/O and do not block on devices.

## Build and test

From the repository root:

```bash
# Rust-side boundary tests (rlib, std test harness, no allocator in the FFI lib)
cargo test --manifest-path crates/openraid-ffi/Cargo.toml -p openraid-ffi

# Clippy and formatting for the separate FFI workspace
cargo fmt --manifest-path crates/openraid-ffi/Cargo.toml --all -- --check
cargo clippy --manifest-path crates/openraid-ffi/Cargo.toml -p openraid-ffi --all-targets -- -D warnings

# Freestanding static library plus the C consumer test
bash tools/ci/ffi_smoke.sh
```

The static library is written to `crates/openraid-ffi/target/release/libopenraid_ffi_static.a`. The C smoke test includes only `openraid.h`, links the archive, and exercises geometry, mapping, parity, parity recovery, mirror recovery, CRC, superblock round-trip/copy selection, and error paths.

The library is built with `openraid-core`'s `alloc` feature disabled. `cargo check --manifest-path crates/openraid-ffi/Cargo.toml -p openraid-ffi` and the release static build are the supported build paths; the release profile sets `panic = "abort"`.

## Adding a function

1. Confirm the operation can be done without allocation or OS calls; otherwise use a caller-workspace API design first.
2. Add the C declaration and contract comments to `openraid.h`.
3. Implement it in `abi.rs` with pointer validation and explicit status mapping.
4. Add Rust boundary tests and extend `tests/c_smoke.c` for the C-facing path.
5. Update this document and the ABI version according to the compatibility rules.
