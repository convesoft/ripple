---
title: Decide whether tests that start a program of another package can drop the thread_local! gap
status: todo
type: task
tags:
  - maintainer
parent: rpl-9ybw0t
discovered_from: rpl-yn27zm
created_at: 2026-12-25T18:04:49Z
---

A test keeps the gap `unresolved-source` for a `thread_local!` if it also started a program of another package or loaded an instrumented shared library. It reruns on every selection.

The gap is needed today. If the package of the test does not depend on the package of the program, an edit to a declaration outside every function of that program does not select the test ([ADR-CHANGE-EFFECTS](../docs/selection.mara.md)). `tool idles` in `crates/cargo-ripple/tests/selection.rs` expects that. Such a test already misses an edited constant of the program.

Recommendation: count how many tests this affects in Mara first. If there are many, let an uncertain change in a package also select the tests that ran a program of the package or of its dependents. The baseline already stores the programs. This selects more tests for such edits and changes an accepted decision, so the maintainer decides.

- [ ] Decide whether an uncertain change selects the tests that ran a program of the package.
- [ ] If so, drop the gap for these tests too.

Measured in Mara at 10968159 with 82e5380 under `ci-affected`: 0 of 1,007 tests keep the gap for this reason. No test ran a program of another package. The recommendation to select by program therefore has no case in Mara today. rpl-4j4zz0 has the measurement.
