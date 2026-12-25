---
title: Attribute executable coverage to individual nextest attempts
status: todo
type: feature
parent: rpl-9ybw0t
blocked_by:
  - rpl-v11pe5
  - rpl-wy2n1n
  - rpl-nwdd6v
created_at: 2026-12-24T21:48:06Z
---

Mara tests start the same executable with different arguments. Ripple needs the code each test exercised, including code in a copied executable.

See [ADR-NEXTEST, ADR-EXACT-EXECUTION, REQ-ATTRIBUTION, REQ-COLLECTION-RESULTS, REQ-EXECUTED-SET, RISK-LOST-CHILD](../docs/collection.mara.md).

- [ ] Use the collection runner to isolate profile files for concurrent attempts and retries. Pass discovery calls through.
- [ ] Map hits from the test and its descendants to Rust items. Show that two commands in the same executable yield distinct coverage. Check a copied executable and a shared library.
- [ ] Reconcile attempts with the expected inventory. Diagnose a conflicting runner, a wrapper that bypasses collection, and a missing result.

- [ ] Exercise a missing test, an extra test, and a same-count substitution across binaries. Check both reported differences. A retry of the same identity must remain a separate attempt of one case.
