## Summary

<!-- What changes, and why? Link issues. -->

## Verification

<!-- Commands and results, or the CI run link. Include the Miri/fuzz result when relevant. -->

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check` |  |
| `cargo clippy --workspace --all-targets -- -D warnings` |  |
| `cargo test --workspace` |  |
| `cargo deny check` |  |
| `python3 tools/ci/content_hygiene.py` |  |
| Miri / fuzz (if core or parser changed) |  |

## Data safety and compatibility

- Failure modes affected and how they are tested:
- On-disk format or API change: yes/no; version impact:
- Platform(s) exercised (Linux / macOS / Windows / simulator only):
- Any destructive real-device testing (should normally be none):

## Checklist

- [ ] Commits are signed off with the DCO (`git commit -s`).
- [ ] Tests cover the new behavior and its refusal/failure paths.
- [ ] Specification, oracle, vectors, and docs are updated where behavior changed.
- [ ] An ADR is included or updated for a cross-cutting or hard-to-reverse decision.
- [ ] No third-party binaries, private data, credentials, or real serial numbers were added.
- [ ] New dependencies are justified and pass the licence/advisory policy.
- [ ] Security or data-loss review is requested where the change needs it.
