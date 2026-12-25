---
title: Run the selected nextest suite without learning new coverage
status: todo
type: feature
parent: rpl-9ybw0t
blocked_by:
  - rpl-ebp9en
created_at: 2026-12-24T21:48:51Z
---

A local developer should get the same tests from `cargo ripple run` that `select` reported for the same inputs. A second run after the same edit must still select those tests.

See [REQ-RUN-PLAN](../docs/selection.mara.md), [REQ-READ-ONLY](../docs/baseline.mara.md), [REQ-EXIT-STATUS](../docs/interface.mara.md), [ADR-EXPLICIT-COLLECTION, ADR-NEXTEST, ADR-EXACT-EXECUTION, REQ-EXECUTED-SET](../docs/collection.mara.md).

- [ ] Compare the executed identities with `select` using profiles, name filters, and duplicate case names in different binaries.
- [ ] Run nothing for an empty selection. Explain a fallback before running the full eligible suite. Propagate a failed test in either mode.
- [ ] Run twice before collection. Verify that Ripple adds no instrumentation and leaves the snapshot and its side files untouched.

- [ ] Run under a named profile with its own default filter. Verify exact identities when two binaries have a case of the same name. An unexpected or missing case must fail the run and identify the discrepancy.
