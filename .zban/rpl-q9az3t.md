---
title: Investigate how to avoid repeating the tests of earlier edits
status: todo
type: task
priority: low
parent: rpl-n4trbd
related:
  - rpl-ddz8qt
created_at: 2026-12-29T16:22:14Z
---

A selection compares with the last collection. On a branch with several edits, each run therefore repeats the tests of the earlier edits, although they passed. `collect --diff` moves the comparison point, but the user must call it and pay for a run with coverage.

Skipping a test only because it passed is not safe. An edit can make it reach code that its old coverage does not name, and a later edit to that code would then miss it. So a test that ran needs new coverage before its result can count.

- [ ] Measure the whole flow below on a series of playground steps in a fresh worktree: how many tests repeat, and what `collect --diff` after each step costs against `run`. Report the first `collect --diff`, which has nothing but the copied baseline, apart from the later ones.
- [ ] Do the first task of rpl-ddz8qt, the measurement with and without a reusable coverage build. If the build makes the first update slow, recommend a higher priority for rpl-ddz8qt. Leave its other tasks.
- [ ] Compare the options: a documented workflow with `collect --diff`, an opt-in refresh after a run, or no change.
- [ ] Ask the maintainer before a run writes to the baseline. REQ-READ-ONLY and ADR-EXPLICIT-COLLECTION now rule that out.

See [REQ-READ-ONLY, ADR-REFRESH-POINT](../docs/baseline.mara.md) and [ADR-EXPLICIT-COLLECTION, REQ-DIFF-COLLECTION](../docs/collection.mara.md).

## The flow to aim for

The maintainer set this goal on 2026-12-29. A new worktree copies the baseline of the main checkout. It then updates its own copy cheaply after each edit, so that later runs do not repeat the tests of earlier edits.

Bring the maintainer one recommendation for this issue and rpl-ddz8qt together.
