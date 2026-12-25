---
title: Explain which tests a workspace change affects
status: todo
type: feature
parent: rpl-9ybw0t
blocked_by:
  - rpl-3qapr0
  - rpl-1sar4z
created_at: 2026-12-24T21:48:51Z
---

A caller needs to distinguish an empty selection, a valid selection of every eligible test, and insufficient evidence. Use the same plan for programmatic callers and local runs.

See [ADR-SEPARATE-SELECTION, REQ-SELECTION-REPORT](../docs/interface.mara.md), [REQ-TEST-SCOPE, REQ-ITEM-CHANGES, REQ-UNCERTAIN-CHANGES](../docs/selection.mara.md), [REQ-READ-ONLY](../docs/baseline.mara.md).

- [ ] Combine item changes, path rules, new tests, and known gaps within the requested suite. Run `cargo ripple select --json` without executing tests or modifying the baseline.
- [ ] Check separate CLI commands in one executable, a shared helper, and a change to an indirect input. Trace each decision to paths, executables, and test identities.
- [ ] Exercise a missing or incompatible snapshot, ambiguous item identity, and a macro change. Verify the fallback reason and distinguish exit statuses 0 and 4.

- [ ] Reproduce [RISK-STALE-INVENTORY](../docs/background.mara.md). Collect two crates, then delete or rename one integration test binary. Before refreshing, run the group with nextest. Omit the stale binary ID, include new cases after a rename, and retain every other selected case.
