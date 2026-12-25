---
title: Inspect baseline compatibility without writing to SQLite
status: todo
type: feature
parent: rpl-9ybw0t
blocked_by:
  - rpl-r2kj12
  - rpl-2qz9cf
created_at: 2026-12-24T21:48:51Z
---

nx-rust checks the baseline before hashing a task. A temporary SQLite journal can prevent a concurrent task from using the snapshot.

See [ADR-BASELINE, ADR-REFRESH-POINT, REQ-READ-ONLY, REQ-CONTEXT, REQ-BASELINE-IDENTITY](../docs/baseline.mara.md), [REQ-STATUS](../docs/interface.mara.md).

- [ ] Implement `cargo ripple status --json` without building or listing tests. Report the identity, path base, retained revisions, coverage gaps, and observed executables.
- [ ] Compare build and runtime inputs, including declared environment values. Explain each mismatch. Show that changing only the test thread count preserves compatibility.
- [ ] Watch the baseline directory throughout inspection. Check a missing, incompatible, and usable baseline, including one copied to a shallow checkout. Verify that no side files appear.

- [ ] Inspect a snapshot with retained coverage from A and a successful refresh at B. Check the reported comparison point and snapshot identity independently of each test's coverage origin.

## Shared contracts

Compare with `baseline::Context::differences` and report from the stored `Header` ([ADR-CONTEXT-INPUTS](../docs/baseline.mara.md)). Digest each manifest without its `metadata` tables. Read declared inputs from the configuration in [ADR-CARGO-METADATA](../docs/interface.mara.md).
