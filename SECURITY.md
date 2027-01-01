# Security policy

OpenRAID is storage software. A security defect can become data loss, so reports are taken seriously even before there is a released binary.

## Report a vulnerability privately

**Do not open a public issue for a suspected vulnerability.**

Use GitHub's private vulnerability reporting for this repository:

**https://github.com/adamgreenwell/openraid/security/advisories/new**

Private reporting is enabled for the repository. If the form is unavailable to you, contact the maintainer through the GitHub profile linked from the [repository](https://github.com/adamgreenwell/openraid) and ask for a private channel before sharing details.

Please include:

- the affected component, file, or specification version, and the commit you tested;
- a minimal reproduction or proof of concept, or the exact malformed input;
- the expected and observed behavior;
- the likely impact (data loss, corruption, privilege boundary, denial of service, information disclosure);
- your environment and any relevant logs with secrets and personal data removed;
- whether you plan to publish, and any deadline you are working toward.

Do not include credentials, personal data, signing keys, or other people's data in a report. Use synthetic disks and test arrays.

## Scope

In scope:

- the portable core (`crates/openraid-core`): ODF parsing and encoding, mapping, parity, recovery, range planning, state machines, and the C ABI boundary when it exists;
- the simulator and conformance tooling where a defect could mask a storage-safety bug;
- future daemon, control API, CLI, platform adapters, drivers, installers, and update mechanisms;
- build, CI, dependency, content-hygiene, and release-signing configuration.

Out of scope for this policy:

- physical theft, hardware tampering, or attacks that already require kernel/administrator compromise;
- vulnerabilities in the operating system, filesystems, or third-party dependencies that are already public and do not affect OpenRAID's use of them (report those upstream; a heads-up is still welcome);
- reading or recovering arrays created by another product or format;
- social engineering, spam, or denial-of-service against GitHub;
- purely theoretical findings without a plausible impact or reproduction.

## Supported versions

OpenRAID is pre-1.0. There are no supported binary releases yet.

| Version | Supported |
| --- | --- |
| `main` (development) | Yes; fixes land on `main` |
| Tagged pre-release binaries | None published yet |
| Anything older than `main` | No |

Once releases exist, this table will list the supported branches and the security-fix window.

## Severity

The maintainer assigns a severity with the reporter's input, using CVSS as an aid where it helps. The primary factor is storage impact:

| Severity | Examples |
| --- | --- |
| **Critical** | Silent data loss or corruption with no warning under ordinary use; code execution in a privileged daemon or kernel context; compromise of signing keys or release artifacts |
| **High** | Data loss or corruption under a plausible crash, fault, or adversarial input; reliable privilege escalation; a defect that prevents recovery of a degraded array |
| **Medium** | Limited data exposure or integrity impact; denial of service of an array or service; a bug that weakens a safety or authorization check without a demonstrated bypass |
| **Low** | Hardening issues, defense-in-depth gaps, or vulnerabilities requiring unusual preconditions |

When uncertain, the maintainer may assign a provisional severity and revise it as the investigation proceeds.

## What to expect

These are good-faith targets for a volunteer-maintained project, not a contractual service level:

- **Acknowledge:** within 3 business days.
- **Initial triage:** within 7 business days, including a provisional severity and the next step.
- **Updates:** at least every 7 days while the report is active.
- **Disclosure target:** coordinated within 90 days of the report, or sooner when a fix is released. Earlier or later disclosure can be agreed with the reporter.

If a defect is being actively exploited or risks immediate data loss, say so in the report so triage can be prioritized.

## Triage and resolution

1. Confirm the report and keep the discussion in the private advisory.
2. Reproduce with a deterministic test, vector, or simulator case where possible.
3. Assign an identifier and severity, and record a tracking item in the private advisory.
4. Develop the fix with a regression test that would fail without it. For parser and recovery defects, add a minimized fuzz input or conformance vector.
5. Review the fix for data-safety and compatibility impact; a format-affecting fix follows the specification process.
6. Publish an advisory and release fixed code. Credit the reporter unless they prefer not to be named.
7. Update the threat model and, when useful, the release notes and recovery documentation.

## Safe harbor

Good-faith security testing is welcome. We will not pursue action against a tester who:

- tests only systems and data they own or are explicitly authorized to test;
- avoids privacy violations, data destruction, and disruption of others;
- follows this coordinated-disclosure process and gives a reasonable time to fix the issue;
- does not publicly disclose details before the agreed date.

Use disposable or synthetic storage. Never run a proof of concept against a disk that contains data you cannot lose.

## Security posture

- OpenRAID has no telemetry and no network listener by default.
- The portable core is `#![forbid(unsafe_code)]`, `no_std`, and tested under Miri and cargo-fuzz.
- Decoders are strict and fail closed; metadata validation and copy selection reject ambiguity rather than guessing.
- Dependencies are checked by `cargo deny`, and the repository has a content-hygiene gate against private data and non-fixture binaries.
- Threat-model work and its review schedule are public in [`docs/threat-model.md`](docs/threat-model.md).

## Related documents

- [Threat model](docs/threat-model.md)
- [Security review record](docs/security-review.md)
- [CI and release gates](docs/ci-release-gates.md)
- [Contributing](CONTRIBUTING.md)
