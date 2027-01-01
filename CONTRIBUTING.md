# Contributing to OpenRAID

OpenRAID is an original open-source implementation. Contributions must be original work or clearly licensed material that is compatible with the project.

## Hard rules

1. **Do not submit third-party installers, application bundles, or binaries** that you do not have the right to redistribute.
2. **Do not copy code, UI text, icons, sounds, localization files, or unique visual layouts** from another product.
3. **Do not add license, activation, serial-number, trial-extension, or update-server bypasses.**
4. **Do not include confidential information, personal data, credentials, or material you do not have permission to publish.**
5. **Keep tests and specifications self-contained.** Do not depend on private logs, local machine data, or unbundled third-party files.
6. **OpenRAID defines its own on-disk format.** Changes that introduce compatibility with another product's format require prior project approval and a separate design review.

## Normal contribution workflow

1. Open an issue describing the behavior or failure mode.
2. Agree on observable acceptance criteria and the affected format or specification version.
3. Add or update a specification or test vector before or alongside the implementation.
4. Keep core logic in the portable core; keep platform code behind the narrow platform interface.
5. Run the checks in the development pipeline document. New storage operations need simulation and fault-injection coverage, not only happy-path tests.
6. Sign off contributions with the Developer Certificate of Origin (`git commit -s`) or the project's eventual CLA. A DCO is the current default proposal.

## Pull-request evidence standard

State:

- what the change proves and how it was tested;
- which operating systems and hardware were used;
- whether any destructive operation on real block devices was involved;
- whether new on-disk-format fields are backward compatible or require a format-version bump;
- whether a security or data-loss review is needed.

Never test write paths against disks that contain data you cannot lose. Use dedicated lab devices or memory-backed test devices.

## License

By contributing, you agree that your contribution is licensed under the Apache License 2.0, unless a separate written agreement applies.
