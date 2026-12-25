---
title: Agree the baseline model, context, identity, and result contracts
status: done
type: task
parent: rpl-9ybw0t
created_at: 2026-12-25T09:51:44Z
closed_at: 2026-12-25T10:04:53Z
---

Four issues start in parallel and two more build on them. Each needs the same baseline value, context comparison, identity, and JSON result. Decide those shapes once and land the shared Rust types before dispatch.

See [ADR-BASELINE-VALUE, ADR-EVIDENCE-IDENTITY, ADR-CONTEXT-INPUTS](../docs/baseline.mara.md), [ADR-RESULT-OUTCOME, ADR-CARGO-METADATA](../docs/interface.mara.md).

- [x] Record the decisions, including the baseline path and the configuration in Cargo metadata.
- [x] Get maintainer approval, then mark the decisions Accepted.
- [x] Add the `baseline` module with the model, the context comparison, and the identity. Cover each rule with a test. Leave SQLite to rpl-2qz9cf and the report types to rpl-r2kj12.
- [x] Point rpl-r2kj12, rpl-2qz9cf, rpl-1mt9y0, rpl-1sar4z, rpl-7dn1w8, and rpl-3qapr0 at the decisions and the types each one owns.

## Summary of Changes

The maintainer approved the five decisions on 2026-12-25 and chose Cargo metadata over a separate file. `crates/cargo-ripple/src/baseline.rs` holds `Baseline`, `Header`, `Refresh`, `Revision`, `TestEvidence`, `TestCoverage`, and `Hits`. `baseline/context.rs` holds the named inputs and their comparison. `baseline/identity.rs` computes the digest. `ItemHash` gained an ordering so that hashes can form a set.

Proof: `pnpm run checks` passed with 67 nextest cases, 7 of them in `baseline_model`, and Mara and zban validation reported no problems.

Ruled out:

- A random identity for each publication. A rerun with the same evidence would change the caller's cache key.
- A context struct with a field for each input. Each new input would change the schema and the report.
- A `ripple.toml` file. Mara already keeps its rules in Cargo metadata.
- Changing `Coverage::unmapped` to relative paths in the collection module. rpl-1mt9y0 edits that file, so the model converts the paths.
- Stub functions for the store and report types. Their issues own them.

Mara IDs: ADR-BASELINE-VALUE, ADR-EVIDENCE-IDENTITY, ADR-CONTEXT-INPUTS, ADR-RESULT-OUTCOME, ADR-CARGO-METADATA.
