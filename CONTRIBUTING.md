# Contributing to OpenRAID

OpenRAID is an original open-source implementation. Contributions must be original work or clearly licensed material that is compatible with the project.

## Hard rules

1. **Do not submit third-party installers, application bundles, or binaries** that you do not have the right to redistribute.
2. **Do not copy code, UI text, icons, sounds, localization files, or unique visual layouts** from another product.
3. **Do not add license, activation, serial-number, trial-extension, or update-server bypasses.**
4. **Do not include confidential information, personal data, credentials, or material you do not have permission to publish.**
5. **Keep tests and specifications self-contained.** Do not depend on private logs, local machine data, or unbundled third-party files.
6. **OpenRAID defines its own on-disk format.** Changes that introduce compatibility with another product's format require prior project approval and a separate design review.

## Licence and sign-off

The project is licensed under the Apache License 2.0; see [`LICENSE`](LICENSE). By contributing, you agree that your contribution is licensed under the same terms unless a separate written agreement applies.

Contributions use the Developer Certificate of Origin (DCO) 1.1. Sign off every commit:

```bash
git commit -s
```

The sign-off adds a `Signed-off-by: Your Name <you@example.com>` line and certifies that you have the right to submit the work under the project licence. See <https://developercertificate.org> for the full DCO text. Do not sign off work you did not author or that you cannot license this way.

## Community and project process

- [Community guidelines](CODE_OF_CONDUCT.md)
- [Architecture decisions](docs/decisions/README.md) and [specification process](docs/spec-process.md)
- [Specification index](specs/README.md)
- [Security policy](SECURITY.md) — report vulnerabilities privately; never open a public issue for one
- [CI checks and release gates](docs/ci-release-gates.md)
- [Lab lanes and device safety](docs/lab-lanes.md)

## Normal contribution workflow

1. Open an issue using the appropriate template, describing the behavior or failure mode.
2. Agree on observable acceptance criteria and the affected format, specification, or API version.
3. For a format, mapping, parity, state, or API change, add or update the specification and conformance vector, or record a cross-cutting decision as an ADR.
4. Add a failing test or counterexample first where practical. Prefer a deterministic simulator case or oracle vector over a hardware-only reproduction.
5. Keep core logic in the portable core; keep platform code behind the narrow platform interface.
6. Run the local checks before pushing:

   ```bash
   cargo fmt --all -- --check
   cargo clippy --workspace --all-targets -- -D warnings
   cargo test --workspace
   cargo deny check
   python3 tools/ci/content_hygiene.py
   cargo test --manifest-path crates/openraid-ffi/Cargo.toml -p openraid-ffi
   bash tools/ci/ffi_smoke.sh
   ```

   For core changes, also run Miri (`MIRIFLAGS="-Zmiri-disable-isolation" cargo +nightly miri test -p openraid-core`) and the relevant fuzz targets if you have a nightly toolchain.

7. Sign off your commits (`git commit -s`) and complete the pull-request template.
8. New storage operations need simulation and fault-injection coverage, not only happy-path tests.

## Pull-request evidence standard

State:

- what the change proves and how it was tested;
- which operating systems and hardware were used;
- whether any destructive operation on real block devices was involved;
- whether new on-disk-format fields are backward compatible or require a format-version bump;
- whether a security or data-loss review is needed;
- whether new dependencies, binary fixtures, or content-hygiene exceptions were added and why.

Never test write paths against disks that contain data you cannot lose. Use dedicated lab devices or memory-backed test devices.

## Reporting security issues

Use GitHub private vulnerability reporting as described in [`SECURITY.md`](SECURITY.md). Do not open a public issue, and do not include secrets, personal data, or other people's data in a report.

## Name and licence review

OpenRAID is the working name, and the licence and name review items are tracked in [ADR 0001](docs/decisions/0001-project-license-and-working-name.md). Do not publish claims of trademark clearance or final legal review status; those items remain open until the ADR checklist is completed.
