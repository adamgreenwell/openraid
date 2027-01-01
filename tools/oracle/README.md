# OpenRAID Python oracle

`oracle.py` is an independent, pure-Python implementation of the OpenRAID mapping and parity rules in [`specs/raid-semantics.md`](../../specs/raid-semantics.md). It is used to generate JSON conformance vectors; it is not part of the production data path.

## Regenerate the vectors

From the repository root:

```bash
python3 tools/oracle/oracle.py
```

By default the vectors are written to `crates/openraid-core/tests/vectors/`.

The generated corpus covers:

- logical-to-member mapping and copy placement for every supported level;
- capacities rounded down to complete stripes;
- P and Q parity for every parity level at zero-length, unaligned, and block-sized widths;
- permitted one- and two-block recovery cases at zero-length, unaligned, and block-sized widths;
- over-limit erasure failures;
- read and write range plans over aligned, unaligned, multi-stripe, zero-length, and pseudo-random ranges;
- capacity and arithmetic rejection cases for checked range plans;
- valid ODF v1 superblocks with copy IDs and multiple geometries;
- corrupt ODF superblocks for each rejected validation rule.

The oracle uses only Python's standard library and shares no code with the Rust implementation.
