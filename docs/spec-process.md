# Specification and architecture-decision process

This document explains how OpenRAID proposals are written, reviewed, approved, and versioned. It is linked from [`README.md`](../README.md) and [`CONTRIBUTING.md`](../CONTRIBUTING.md).

## When to write a specification

Write or update a specification when a change affects one of these:

- the on-disk format, metadata layout, checksums, or generation rules;
- RAID mapping, capacity, parity, reconstruction, or range-plan semantics;
- array, member, import, degraded, rebuild, or recovery state;
- simulator crash models and fault semantics used as conformance evidence;
- the control API, CLI contract, or another interoperability surface.

Small internal refactors and bug fixes that do not change observable behavior need only tests and review. A decision that spans components but is not a format contract belongs in an ADR under [`docs/decisions/`](decisions/README.md).

## Specification lifecycle

| Status | Meaning |
| --- | --- |
| **Draft** | Proposal under discussion; text and bindings may change. |
| **Review** | Stable enough for a requested review; blocking comments are tracked. |
| **Accepted** | The design is approved; implementation and test vectors may follow. |
| **Implemented** | The specified behavior is implemented and covered by conformance tests. |
| **Frozen** | Compatibility is promised; changes require a new format or API version. |
| **Superseded** | Replaced by a newer specification or version; retained for history. |

The current status and version appear at the top of each specification. A specification may be implemented in stages; the status line must state what is implemented and by which crate or version.

## Proposal workflow

1. **Describe the observable behavior.** Open an issue with the scenario, constraints, and what must never happen.
2. **Pick the owning layer.** Format, mapping/parity, state, simulator, adapter contract, control API, or UI. Do not hide a format rule inside a platform adapter.
3. **Draft the specification.** Copy [`specs/template.md`](../specs/template.md) to `specs/<short-name>.md`, or update the existing specification. Keep normative requirements separate from rationale.
4. **Add the independent oracle or vectors first where practical.** For format, mapping, parity, and state changes, extend `tools/oracle/oracle.py` or add deterministic cases before implementation lands.
5. **Request review.** The pull request must summarize the data-safety impact, compatibility impact, alternatives, and test evidence.
6. **Record the decision.** A cross-cutting or hard-to-reverse choice also gets a short ADR linking the specification.
7. **Implement and verify.** Update Rust code, tests, vectors, and documentation together. A spec change without matching conformance evidence is not complete.

## Review criteria

Reviewers should be able to answer each of these questions from the proposal and its tests:

### Data safety

- What can be lost, corrupted, or misidentified if this logic is wrong?
- What happens on a crash, torn write, stale member, missing member, duplicate arrival, or ambiguous metadata?
- Does every failure path fail closed or return an explicit error instead of partial data?
- Is the independent oracle or test fixture updated, and does the simulator cover the relevant interleavings?

### Compatibility and format version

- Does the change alter an existing byte, field, error meaning, or default?
- Can an older reader reject unsupported input read-only without writing?
- Is a format-version, API-version, or capability bump required?
- What happens on downgrade or when a newer application meets older metadata?
- Are existing vectors still valid, or is the change explicitly versioned?

### Security and privilege

- Does the change affect untrusted-input parsing, path/name handling, privilege boundaries, or secret handling?
- Are sizes and indices checked for overflow and out-of-range values?
- Does the change need a threat-model update or a security review?
- Are diagnostics and logs free of user data, serial numbers, and credentials by default?

### Testability and portability

- Is the behavior deterministic and observable without physical hardware where possible?
- Is the rule implemented once in the portable core rather than per platform?
- Do the clock, allocation, and OS assumptions work for the freestanding core profile?
- Are platform-specific behaviors called out rather than hidden behind a common label?

### Operations and users

- What does a user see when the operation is refused or fails partway?
- Are recovery, rollback, and manual intervention documented?
- Does the change alter performance or capacity in a way that needs a baseline?

## Approval and versioning

- A specification is accepted when the owning maintainer approves and no blocking review comment remains unresolved. Format-freezing or compatibility-breaking changes require explicit maintainer sign-off.
- Draft documents use a version such as `Draft v0.1`. Accepted on-disk formats use `v1.0` and an independent version policy. Application releases do not imply a format bump.
- Backward-compatible clarifications may keep the version and add a change-log entry.
- A change that alters interpretation of existing bytes or behavior requires a new major format/API version, a new specification or branch, and an explicit compatibility statement. Never silently redefine an existing field.
- Once a format is frozen, update the version policy and compatibility matrix before any change is merged.

## Relationship between specifications and ADRs

| Document | Captures | Lives in |
| --- | --- | --- |
| Specification | Normative byte layouts, equations, state rules, and validation behavior | [`specs/`](../specs/README.md) |
| ADR | Why a cross-cutting or hard-to-reverse choice was made, alternatives, consequences | [`docs/decisions/`](decisions/README.md) |
| Test plan | How behavior is validated across simulation, VMs, and hardware | [`04-test-plan.md`](04-test-plan.md) |
| Issue | A concrete change with acceptance criteria | GitHub issues |

An ADR may link several specifications; a specification may cite an ADR for rationale. If they disagree, the specification defines the required behavior and the ADR must be corrected or superseded.

## Keeping documents honest

- Update the status line when implementation or freezing changes.
- Keep links and vector counts current; the oracle README and test files are part of the specification's evidence.
- Prefer a small, tested increment over a large speculative rewrite. Record open questions explicitly instead of hiding them in prose.
- Remove or supersede stale "not yet specified" items when they are resolved.
