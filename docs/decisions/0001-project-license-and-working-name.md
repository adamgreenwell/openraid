# ADR 0001: Project licence and working name

**Status:** Accepted as a working decision. Name and licence review items remain open and are tracked below.

**Owners:** project maintainer

## Context

OpenRAID is a new open-source storage project. Contributors and downstream users need to know the licence, the terms of contribution, and the name under which the project is published before the codebase and community grow. The name is a working name until a formal clearance review is completed.

## Decision

- The project is licensed under the **Apache License 2.0**. The full licence is in [`LICENSE`](../../LICENSE).
- **OpenRAID** is the working project and product name.
- Contributions are accepted under the Apache License 2.0 and require a Developer Certificate of Origin sign-off (`git commit -s`).
- Community conduct, issue and pull-request templates, and the security reporting path are published in the repository. The current reporting path is GitHub private vulnerability reporting through [`SECURITY.md`](../../SECURITY.md).
- The project does not bundle or redistribute another product's binaries, installers, or assets. Dependency licences are checked by `cargo deny` and the policy in [`deny.toml`](../../deny.toml).

## Consequences

- Contributors and users have a clear default licence and contribution baseline from the start.
- New dependencies must be compatible with the allowed licence policy and are reviewed in the dependency check.
- The name and any associated marks are not yet formally cleared; the project must not claim trademark rights or treat the working name as final until the review items below are closed.
- This record is an engineering decision and is not legal advice. A qualified review is required before a public binary release.

## Alternatives considered

| Alternative | Why it was not chosen |
| --- | --- |
| MIT or a permissive dual licence | Apache-2.0 provides an explicit patent grant and a clear contribution baseline; a change would need a new ADR and contributor consent. |
| No licence until launch | Without a licence the code is not reusable and contributions have unclear terms. |
| A product name chosen without review | A name can become costly to change after packaging, signing certificates, and community references exist. The working name is used while clearance is tracked. |

## Safety, security, and compatibility

- The licence and name do not change on-disk formats or APIs.
- The security reporting path must remain available before public announcements; see [`SECURITY.md`](../../SECURITY.md).
- The project does not claim compatibility with another product's on-disk format, management interface, branding, or licensing system.

## Review items

- [ ] Complete a formal name and trademark clearance review for **OpenRAID** in the planned distribution jurisdictions before public beta.
- [ ] Re-check Apache-2.0 compatibility whenever a new dependency is added, and update [`deny.toml`](../../deny.toml) only after review.
- [ ] Obtain legal review of signing, distribution, and third-party notices before the first signed binary release.
- [ ] Revisit the name or licence if either review identifies a conflict; record the outcome in a new ADR.

## References

- [`LICENSE`](../../LICENSE)
- [`CONTRIBUTING.md`](../../CONTRIBUTING.md)
- [`SECURITY.md`](../../SECURITY.md)
- [`docs/ci-release-gates.md`](../ci-release-gates.md)
