---
title: Investigate how to avoid repeating the tests of earlier edits
status: todo
type: task
priority: low
parent: rpl-n4trbd
created_at: 2026-12-29T16:22:14Z
---

A selection compares with the last collection. On a branch with several edits, each run therefore repeats the tests of the earlier edits, although they passed. `collect --diff` moves the comparison point, but the user must call it and pay for a run with coverage.

Skipping a test only because it passed is not safe. An edit can make it reach code that its old coverage does not name, and a later edit to that code would then miss it. So a test that ran needs new coverage before its result can count.

- [ ] Measure on a series of playground steps how many tests repeat, and what `collect --diff` after each step costs against `run`.
- [ ] Compare the options: a documented workflow with `collect --diff`, an opt-in refresh after a run, or no change.
- [ ] Ask the maintainer before a run writes to the baseline. REQ-READ-ONLY and ADR-EXPLICIT-COLLECTION now rule that out.

See [REQ-READ-ONLY, ADR-REFRESH-POINT](../docs/baseline.mara.md) and [ADR-EXPLICIT-COLLECTION, REQ-DIFF-COLLECTION](../docs/collection.mara.md).
