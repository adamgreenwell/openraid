# Architecture decisions

Architecture decision records (ADRs) capture decisions that affect more than one component, the on-disk format, the security model, or the long-term compatibility promise. Small implementation choices belong in code review, an issue, or a pull request; a decision that would be expensive to reverse belongs here.

The full proposal and review process, including the criteria reviewers apply, is in [`../spec-process.md`](../spec-process.md).

## Process

1. Open an issue describing the decision, alternatives, and consequences.
2. Copy [`template.md`](template.md) to the next four-digit number, for example `0003-short-title.md`.
3. Keep the record short: context, decision, consequences, alternatives, and review items.
4. Ask for review on the pull request. A format-affecting decision also needs the corresponding change to a specification under [`specs/`](../../specs/README.md).
5. Set the status when merged: `Proposed`, `Accepted`, `Superseded`, or `Rejected`. Do not rewrite accepted history; add a new ADR that supersedes it.

## Index

| ADR | Decision | Status |
| --- | --- | --- |
| [0001](0001-project-license-and-working-name.md) | Project licence and working name | Accepted |
| [0002](0002-portable-core-boundary.md) | Portable core boundary and freestanding policy | Accepted |
| [0003](0003-linux-desktop-toolkit.md) | Linux desktop client toolkit and v1 scope | Accepted |
| [0004](0004-macos-driverkit-data-plane.md) | macOS data plane through a DriverKit software SCSI controller | Proposed |

## Related

- [Specification process](../spec-process.md)
- [Specification index](../../specs/README.md)
- [Contributing](../../CONTRIBUTING.md)
