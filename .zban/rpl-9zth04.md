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

See [ADR-EXPLICIT-COLLECTION, REQ-DIFF-COLLECTION, REQ-EXECUTED-SET](../docs/collection.mara.md), [ADR-REFRESH-POINT, REQ-REFRESH-OUTCOME, REQ-PUBLISH-BASELINE](../docs/baseline.mara.md), [REQ-EXIT-STATUS](../docs/interface.mara.md).

- [ ] Run `cargo ripple collect --diff` over successive changes. Check updated coverage, preserved hashes for untouched tests, filtered tests, and confirmed removals.
- [ ] Separate the revision checked from the revisions used for coverage. Check an equivalent refresh without Git.
- [ ] Distinguish a refresh of unchanged gaps from a write with gaps, a new loss of coverage, a test failure, and a refusal. Verify the reported baseline identity and preserved data after failures.

- [ ] Start at A. At B, change an input outside Rust coverage and refresh. Retain an unaffected test from A. At B and after a narrow edit at C, verify that the input from B no longer widens selection. Repeat without Git.
- [ ] Force a full collection with an input whose impact cannot be bounded. Require the report to name the path. On failure, verify that both the comparison point and previous coverage survive.
- [ ] Check an empty plan and unchanged known gaps. Require status 0 and a current comparison point without rewriting the origins of untouched coverage. Refuse a filter that omits an affected test.

- [ ] Under a profile that excludes the performance binary, refresh a single case with a namesake in another binary. Compare the plan with nextest's report. For an unexpected or missing case, verify that the previous snapshot remains byte-for-byte intact.

- [ ] Reproduce [RISK-STALE-INVENTORY](../docs/background.mara.md). Compare a filtered, a skipped, and a deleted binary. Verify that only confirmed removals lose stored coverage. A renamed binary must refresh without passing its stale ID to nextest.
