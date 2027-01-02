# CI checks, required status, and release gates

**Status:** the pull-request checks below are implemented in `.github/workflows/ci.yml`. The protected signing and release jobs are a design for the maintainer to enable once signing credentials and release environments exist; they are intentionally not active yet.

## Pull-request checks

Every push to `main` and every pull request runs these jobs. Names are the GitHub Actions job names and should be the required status checks configured in branch protection.

| Required check | What it runs | What it proves |
| --- | --- | --- |
| **Rust format, lint, and tests** | `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` | Formatting, warnings, the full stable-Rust unit/vector/property suite, the simulator tests, the deterministic mutation smoke tests, and the Unix control daemon accept-loop/endpoint tests |
| **Content hygiene** | `python3 tools/ci/content_hygiene.py` | No executable or other binary content outside the small fuzz seed fixtures, no credential-like material or host paths, and no secret-bearing file names |
| **Dependency policy** | `cargo deny check` using `deny.toml` | Allowed licences only, no known advisories or yanked crates, crates.io as the only source, no git dependencies, and no wildcard requirements |
| **Miri** | `cargo +nightly miri test -p openraid-core` with filesystem isolation disabled so vector tests can read committed files | The portable core tests run under the Miri interpreter; bulk vector and mutation sweeps are gated under `cfg(miri)` and run in the normal test job |
| **Fuzz smoke** | Four bounded `cargo fuzz` sessions (`odf_decode`, `odf_reseal`, `control_inputs`, `control_protocol`) | The ODF decoder rejects arbitrary bytes or accepts only canonical blocks, field validation is exercised past the checksum, plan invariants hold for arbitrary control inputs, and every control-protocol input yields valid JSON responses |
| **C ABI smoke** | FFI workspace format/clippy, `cargo test` for the boundary crate, `bash tools/ci/ffi_smoke.sh`, then the same C smoke with `OPENRAID_SANITIZE=1` (ASan/UBSan) | The allocation-free C ABI compiles, links as a freestanding static library, and passes a C consumer test with the public header under sanitizers |
| **Windows control transport** | `cargo test -p openraid-control` on `windows-latest` | The named-pipe transport, peer-user token check, framing, typed client, and `openraidctl` named-pipe CLI work on a real Windows runner |
| **macOS identity mapping** | `swift test --package-path macos/OpenRAIDIdentity` on `macos-latest` | The Swift identity package builds and its pure fixtures and live IOKit/Disk Arbitration collector tests pass on a hosted macOS runner |
| **macOS storage helper** | `swift test --package-path macos/OpenRAIDStorageHelper` and `scripts/package-helper.sh` on `macos-latest` | The helper library builds and its user-client status/target-config/read-pattern validation, async completion layout, reconnect-policy, and bounded request-table tests pass; the ad-hoc-signed `OpenRAIDStorageHelper.app` bundle, LaunchDaemon plist, entitlement, and install/remove script syntax verify on a hosted macOS runner |

The full vector suite includes inputs that make Miri impractical (thousands of 4096-byte CRC computations, range plans, and multi-kilobyte scrub sweeps). Those tests carry explicit `cfg_attr(miri, ignore = "...")` annotations or a file-level `cfg(not(miri))`; they are not removed and still run in the normal test job.

The Rust job also generates and uploads the `security-test-summary` artifact via `tools/ci/security_summary.py`. Release candidates must attach that artifact for the tagged commit; it lists the configured gates, fuzz targets, dependency policy, scope, and known platform limitations. It is a summary of the gate inventory and scope, not a substitute for reading individual CI job conclusions and the threat register.

## Branch protection

Recommended settings for `main`, to be applied by a repository administrator:

1. Require a pull request before merging, with at least one review for changes outside documentation.
2. Require the seven checks above to pass and require branches to be up to date before merging.
3. Require conversation resolution and dismiss stale approvals after new commits.
4. Require linear history; block force pushes and branch deletion.
5. Apply the rules to administrators as well, except the protected release environment path used for tag publication.
6. Require the workflow files, `deny.toml`, and `tools/ci/` to be reviewed by a maintainer. A pull request must not be able to change the content-hygiene rules or the set of required checks.
7. Keep the default `GITHUB_TOKEN` read-only (`permissions: contents: read` is set at workflow level).

GitHub only accepts an existing check name as required, so enable the protection after the first workflow run on `main` has produced all seven job names.

## Gate mechanics

### Content hygiene

`tools/ci/content_hygiene.py` scans every tracked and untracked non-ignored file. It is intentionally generic: the public repository does not embed a list of private names or lab identifiers. It rejects:

- files with executable suffixes or executable magic (ELF, Mach-O, PE, universal Mach-O, `ar` archives);
- binary content except small `fuzz/corpus/*/seed.bin` fixtures (at most 8192 bytes);
- symlinks, secret-bearing names (private keys, keystores, provisioning profiles, `.env` files), and environment files other than public `.env.example`/`.env.sample`/`.env.template`;
- absolute user home or removable-volume paths, private key markers, common credential token formats, and private IPv4 addresses.

Placeholders and test vectors use synthetic values only. If a new fixture legitimately needs binary content, add a narrow, documented allowlist rule in the same pull request; do not disable the scanner.

### Dependency policy

`deny.toml` is the single source of truth. The production workspace currently has no third-party runtime dependencies; `serde_json` is a dev-dependency used only to read conformance vectors. New dependencies must update the policy if they use a new licence, and the advisory check is blocking. Do not add git dependencies or path dependencies outside the workspace to the published crates.

Run locally with:

```bash
cargo deny check
python3 tools/ci/content_hygiene.py
```

### Fuzzing

Targets live in `fuzz/` and are deliberately outside the root workspace. CI runs bounded sessions rather than unbounded campaigns. A crash report, minimized input, or new invariant should become a committed regression test or vector before the fix is merged. Locally generated corpora and artifacts are ignored by git.

`.github/workflows/fuzz-schedule.yml` runs a daily campaign over every target (`control_protocol` covers the control JSON decoder and in-process service), minimizes the cached corpus with `cargo fuzz cmin`, and uploads crash artifacts on failure. Committed seeds live under `fuzz/corpus/*/seed.*`; generated corpus entries are not committed.

### Sanitizers

The C ABI C smoke test is compiled and run with AddressSanitizer and UndefinedBehaviorSanitizer (`OPENRAID_SANITIZE=1`). Rust fuzz targets are built with cargo-fuzz's sanitizer instrumentation, and the portable core is exercised under Miri. The platform drivers will need their own sanitizer/static-analysis plan when those toolchains are available.

### Miri

Miri runs only the portable core; the simulator uses file-backed devices and belongs in the stable test job. If a core test becomes too slow under Miri, prefer a focused `cfg_attr(miri, ignore = "...")` annotation with a stated reason and keep the test in the normal suite.

## Protected signing and release jobs

This section is the design that will be implemented once release credentials exist. Until then there is no automated binary release, no signing key in the repository, and no release job that can publish artifacts.

### Trust boundary

- Pull-request workflows never receive signing, notarization, registry, or release tokens.
- Release jobs run only from a protected tag on `main` after the same commit has passed the seven required checks.
- Signing material lives in a protected GitHub Environment (for example `release`) with required reviewers, deployment restricted to `v*` tags, and secrets scoped to that environment. Keys stay in an HSM/KMS or an external signing service where the platform allows it.
- Workflow files, environment settings, and signing configuration require maintainer review. A pull request cannot change which artifacts are signed or where they are published.
- Release builds use pinned toolchains and locked dependencies (`--locked`), a recorded build image, and no uncommitted generated files.

### Planned release workflow

The future `.github/workflows/release.yml` will use a tag trigger such as `v*` and `workflow_dispatch` from `main`, least-privilege permissions, and separate build, sign, verify, and publish jobs. Sketch:

```yaml
name: Release

on:
  push:
    tags: ["v*"]
  workflow_dispatch:

permissions:
  contents: read

jobs:
  source-gate:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
        with:
          fetch-depth: 0
      - name: Require tag on main and passing required checks
        run: ./tools/ci/verify-release-source.sh
  build:
    needs: source-gate
    strategy:
      matrix:
        include:
          - os: ubuntu-latest
            artifact: linux
          - os: macos-latest
            artifact: macos
          - os: windows-latest
            artifact: windows
    runs-on: ${{ matrix.os }}
    steps:
      - uses: actions/checkout@v4
      - name: Build with locked dependencies
        run: cargo build --locked --release
      - name: Generate SBOM and provenance inputs
        run: ./tools/ci/sbom.sh "${{ matrix.artifact }}"
      - uses: actions/upload-artifact@v4
        with:
          name: unsigned-${{ matrix.artifact }}
          path: dist/unsigned
  sign:
    needs: build
    environment: release
    runs-on: ubuntu-latest
    permissions:
      contents: write
      id-token: write
      attestations: write
    steps:
      - uses: actions/download-artifact@v4
      - name: Sign platform artifacts
        run: ./tools/ci/sign-release.sh
      - name: Publish checksums and signed manifest
        run: ./tools/ci/publish-release.sh
```

The script names and artifact layout are illustrative placeholders; the invariants are what matter:

1. **Source gate:** the tag must point at a commit reachable from `main`, the tag must be signed, and the required checks must have passed on that commit.
2. **Build:** each platform builds from the locked workspace with a pinned toolchain. No PR-supplied binary is accepted as input.
3. **SBOM and provenance:** produce a dependency manifest (SPDX or CycloneDX), a toolchain/build-environment manifest, and build provenance attestations tied to the source digest.
4. **Sign:** platform keys sign only the artifacts produced by the build stage. Linux package/repository metadata, macOS Developer ID app/helper/kext and notarization stapling, and Windows Authenticode binaries/drivers and catalogs are handled in separate, least-privilege steps.
5. **Verify:** a fresh job downloads the signed artifacts, checks signatures and checksums, validates the SBOM against the build graph, and confirms the file list matches expected outputs before publication.
6. **Publish:** only the verified set is attached to the tag release or repository. Publication is idempotent and refuses to overwrite an existing version.

### Artifact contents

Every candidate release should include:

- source tag and commit digest;
- toolchain and build-environment manifest;
- SBOM;
- platform packages and a signed manifest;
- SHA-256 checksums;
- test summary with OS versions, hardware, and known exclusions;
- format-version and downgrade-compatibility statement.

See [`release-process.md`](release-process.md) for the current SBOM/checksum tooling, build-environment record, reproducibility policy, and signed tag/manifest procedure. CI uploads `release-metadata` (CycloneDX SBOM and `SHASUMS256.txt`) and `security-test-summary` artifacts on each run; signed release tags and package publication remain blocked on a maintainer signing key and the platform build artifacts.

### Secrets and incident response

- Use short-lived OIDC credentials where supported; otherwise store long-lived tokens only in the protected environment.
- Never print secrets or full environment dumps in workflow logs. Enable secret scanning and push protection at the repository level.
- If a signing credential is exposed, revoke it first, then rotate, audit published artifacts, and document the incident in the security process described in `SECURITY.md`.
- The maintainer must enable branch protection, tag protection, and the `release` environment in repository settings; those settings are not represented in source control.
