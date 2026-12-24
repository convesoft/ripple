---
title: Refresh affected coverage without discarding earlier evidence
status: todo
type: feature
parent: rpl-9ybw0t
blocked_by:
  - rpl-ebp9en
created_at: 2026-12-24T21:48:51Z
---

An incremental collection can rerun only tests that already lack coverage. The caller needs to know whether the refresh stored anything, succeeded unchanged, or refused to replace the baseline.

See [ADR-EXPLICIT-COLLECTION, REQ-DIFF-COLLECTION](../docs/collection.mara.md), [REQ-REFRESH-OUTCOME, REQ-PUBLISH-BASELINE](../docs/baseline.mara.md), [REQ-EXIT-STATUS](../docs/interface.mara.md).

- [ ] Run `cargo ripple collect --diff` over successive changes. Check updated coverage, preserved hashes for untouched tests, filtered tests, and confirmed removals.
- [ ] Separate the revision checked from the revisions used for coverage. Check an equivalent refresh without Git.
- [ ] Distinguish a refresh of unchanged gaps from a write with gaps, a new loss of coverage, a test failure, and a refusal. Verify the reported baseline identity and preserved data after failures.
