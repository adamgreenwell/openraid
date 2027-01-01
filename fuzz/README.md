# OpenRAID fuzz targets

These are [cargo-fuzz](https://github.com/rust-fuzz/cargo-fuzz) / libFuzzer targets for the portable core. They are intentionally not members of the root Cargo workspace so a normal `cargo test --workspace` does not require a nightly toolchain or libFuzzer.

## Targets

| Target | Purpose |
| --- | --- |
| `odf_decode` | Raw bytes into `Superblock::decode`, including truncation and checksum corruption. Any accepted block must re-encode to the exact input. |
| `odf_reseal` | Recomputes the checksum after mutation so geometry, bounds, flags, identity, and reserved-region validation are exercised past the checksum gate. |
| `control_inputs` | Structured geometry and range-plan inputs. Accepted plans must stay within member capacity and follow read/write role rules. |
| `control_protocol` | Raw UTF-8 bytes into the control protocol decoder and in-process service. Every response must be valid JSON with an id and ok field. |

## Run locally

```bash
cargo install cargo-fuzz --locked
cargo +nightly fuzz run odf_decode
cargo +nightly fuzz run odf_reseal
cargo +nightly fuzz run control_inputs
cargo +nightly fuzz run control_protocol
```

Pass `-- -runs=10000 -seed=1` for a bounded run. The corpus directories start from a small valid seed and grow locally; CI runs bounded sessions without committing generated corpus files.

The same invariants are checked deterministically on stable in `crates/openraid-core/tests/fuzz_smoke.rs`, which runs under Miri and in the normal test job.

No target writes to storage: decoders are pure and any accepted ODF block must be canonical.

## Scheduled campaign and corpus minimization

`.github/workflows/fuzz-schedule.yml` runs each target for a bounded nightly campaign and then runs `cargo fuzz cmin` to minimize the cached corpus. Corpus directories are cached between runs; seed files under `fuzz/corpus/*/seed.*` are committed. Crash artifacts are uploaded when a run fails and must be minimized with `cargo fuzz tmin <target> <artifact>` and turned into a regression test or committed seed before closing the finding.
