# OpenRAID release build, SBOM, checksums, and signing procedure

**Status:** SBOM and checksum tooling are implemented and exercised in CI. No release candidate, platform packages, or signed release tag exists yet. Signed tag/manifest creation requires a maintainer signing key that is not configured in this repository; it must be provided through the protected release environment. Binary reproducibility has not yet been verified because no installers/packages are built.

This document complements the protected release workflow design in [`ci-release-gates.md`](ci-release-gates.md).

## Build environment

Current source-level build baseline:

- Rust stable **1.101.0** and Cargo from the same toolchain; `Cargo.lock` committed;
- Linux CI on Ubuntu (`ubuntu-latest`) for the workspace;
- optional nightly toolchain for Miri and cargo-fuzz (not used for release binaries);
- release profile sets `panic = "abort"` for the C ABI static library;
- `SOURCE_DATE_EPOCH` should be set from the source commit time when generating release metadata.

The Rust ABI and crate metadata are not a promise of byte-identical binaries across operating systems, linkers, SDKs, or compiler versions. The reproducibility policy is:

1. Build release artifacts from locked dependencies with the pinned toolchain and no uncommitted changes.
2. Record the toolchain, operating system image, linker/SDK versions, environment variables, commit, and artifact hashes.
3. Attempt repeated builds on the same pinned environment and compare SHA-256 hashes.
4. If byte-for-byte reproduction is impossible for a platform, document the unavoidable variance and its cause in the release record; never claim reproducibility that was not measured.
5. No platform packages exist yet, so the macOS/Windows/Linux binary reproducibility checks are open release-candidate work.

## SBOM

`tools/release/sbom.py` reads `cargo metadata --format-version 1 --locked --all-features` and emits CycloneDX 1.5 JSON:

```bash
SOURCE_DATE_EPOCH="$(git log -1 --format=%ct)" \
  python3 tools/release/sbom.py --commit "$(git rev-parse HEAD)" \
  --output dist/openraid-sbom.cdx.json
```

The SBOM includes:

- the `openraid` application component;
- every workspace and dependency crate in the metadata graph with name, version, package URL, SPDX licence/expression, workspace flag, and source when external;
- the source commit as `openraid:commit`;
- a timestamp from `--timestamp`, `SOURCE_DATE_EPOCH`, or the current UTC time.

CI regenerates the SBOM and uploads it in the `release-metadata` artifact on every workflow run. A release candidate must attach the artifact built from the tagged commit. The SBOM describes the Rust dependency graph; when platform packages/installers are added they must be included in the release SBOM.

`tools/release/test_release_tools.py` checks the SBOM format, required components, licence mapping, workspace properties, and commit metadata.

## Checksums

`tools/release/checksums.py` creates and verifies SHA-256 manifests:

```bash
python3 tools/release/checksums.py --dir dist
python3 tools/release/checksums.py --dir dist --verify
```

The manifest is `dist/SHASUMS256.txt`, one line per artifact: lowercase SHA-256 hex, two spaces, relative artifact path. Generation excludes the manifest itself and includes nested artifacts. Verification reports malformed lines, missing files, and mismatches with a non-zero exit code.

CI generates and verifies checksums for the metadata artifact. Release candidates must additionally generate checksums over every platform package/installer and publish the manifest alongside the packages.

## Signed tags and manifests

The release tag and checksum/SBOM manifest must be signed by a maintainer key held in the protected release environment, never in a pull-request job:

```bash
git tag -s vX.Y.Z -m "OpenRAID vX.Y.Z"
git verify-tag vX.Y.Z
gpg --detach-sign --armor dist/SHASUMS256.txt
gpg --verify dist/SHASUMS256.txt.asc dist/SHASUMS256.txt
```

Requirements:

- signing keys are generated/stored outside the repository; no private key is committed;
- the tag points at a commit reachable from `main` that passed all required checks;
- worktree is clean and the commit matches the CI run used for the artifact SBOM;
- verify the signed tag and manifest before publishing any package;
- if a key is lost or exposed, follow the rotation/incident process in [`SECURITY.md`](../SECURITY.md).

No signing key is currently configured for this checkout (`git config user.signingkey` is unset and no GPG secret key is available), so no signed release tag or manifest has been created. Do not publish an unsigned release tag as if it were protected; this is a maintainer-credential gate.

## Release-candidate sequence (when platform packages exist)

1. Ensure all required checks are green on `main` and the worktree is clean.
2. Set `SOURCE_DATE_EPOCH` from the commit timestamp; build every platform package from `--locked` sources with the pinned toolchain in the protected environment.
3. Run repeat builds where feasible and compare hashes; record unexplained variance.
4. Generate `dist/openraid-sbom.cdx.json` and include platform package contents; generate `dist/SHASUMS256.txt` over all artifacts; verify it.
5. Sign the tag and the checksum/SBOM manifest in the protected release environment; verify signatures in a fresh job.
6. Publish only the verified set and attach the security test summary, SBOM, checksums, manifest signature, test matrix/exclusions, and format-version compatibility statement.
7. Archive the build/toolchain manifest and release record.

## Current open items

- [ ] Provide a maintainer signing key through the protected release environment and verify signed-tag creation.
- [ ] Build and hash actual platform packages and measure reproducibility.
- [ ] Extend the SBOM with package contents and any non-Rust dependencies.
- [ ] Publish checksums and signatures alongside packages in the release workflow.
- [ ] Enable branch/tag protection and the protected release environment in repository settings.
