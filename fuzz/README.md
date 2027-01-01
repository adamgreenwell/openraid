# OpenRAID fuzz targets

These are [cargo-fuzz](https://github.com/rust-fuzz/cargo-fuzz) / libFuzzer targets for the portable core. They are intentionally not members of the root Cargo workspace so a normal `cargo test --workspace` does not require a nightly toolchain or libFuzzer.

## Targets

| Target | Purpose |
| --- | --- |
| `odf_decode` | Raw bytes into `Superblock::decode`, including truncation and checksum corruption. Any accepted block must re-encode to the exact input. |
| `odf_reseal` | Recomputes the checksum after mutation so geometry, bounds, flags, identity, and reserved-region validation are exercised past the checksum gate. |
| `control_inputs` | Structured geometry and range-plan inputs. Accepted plans must stay within member capacity and follow read/write role rules. |

## Run locally

```bash
cargo install cargo-fuzz --locked
cargo +nightly fuzz run odf_decode
cargo +nightly fuzz run odf_reseal
cargo +nightly fuzz run control_inputs
```

Pass `-- -runs=10000 -seed=1` for a bounded run. The corpus directories start from a small valid seed and grow locally; CI runs bounded sessions without committing generated corpus files.

The same invariants are checked deterministically on stable in `crates/openraid-core/tests/fuzz_smoke.rs`, which runs under Miri and in the normal test job.

No target writes to storage: decoders are pure and any accepted ODF block must be canonical.
