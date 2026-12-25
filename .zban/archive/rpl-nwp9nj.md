---
title: Run the selected nextest suite without learning new coverage
status: done
type: feature
parent: rpl-9ybw0t
blocked_by:
  - rpl-ebp9en
created_at: 2026-12-24T21:48:51Z
closed_at: 2026-12-25T14:55:59Z
---

A local developer should get the same tests from `cargo ripple run` that `select` reported for the same inputs. A second run after the same edit must still select those tests.

See [REQ-RUN-PLAN](../docs/selection.mara.md), [REQ-READ-ONLY](../docs/baseline.mara.md), [REQ-EXIT-STATUS](../docs/interface.mara.md), [ADR-EXPLICIT-COLLECTION, ADR-NEXTEST, ADR-EXACT-EXECUTION, REQ-EXECUTED-SET](../docs/collection.mara.md).

- [x] Compare the executed identities with `select` using profiles, name filters, and duplicate case names in different binaries.
- [x] Run nothing for an empty selection. Explain a fallback before running the full eligible suite. Propagate a failed test in either mode.
- [x] Run twice before collection. Verify that Ripple adds no instrumentation and leaves the snapshot and its side files untouched.

- [x] Run under a named profile with its own default filter. Verify exact identities when two binaries have a case of the same name. An unexpected or missing case must fail the run and identify the discrepancy.

## Summary of Changes

`cargo ripple run` carries out the answer of `decide` with the ordinary build and reports what ran ([ADR-RUN-REPORT](../docs/interface.mara.md), Draft).

- `run.rs` holds the command. `decide` now hands over the `TestSuite` that it listed, and `decision::list` lists one for a full suite.
- `collection::execute` runs a plan without the collection runner. It shares the JUnit report and the comparison with `collect`.
- Both modes use `TestSuite::plan`, so nextest gets one exact restriction.
- `run` handles SIGINT and SIGTERM as `collect` does.

Implements REQ-RUN-PLAN, REQ-READ-ONLY, REQ-EXECUTED-SET, ADR-EXACT-EXECUTION, and ADR-RUN-REPORT.

### Proof

- `cargo nextest run --test run_command`: 7 of 7 passed. The tests of the fixture record their own identities.
- 12 deliberate faults, such as a match by test name alone or an ignored mismatch, each failed at least one of these tests.
- `pnpm run checks`: 234 of 234 passed. An earlier run beside other heavy work failed one interruption test of `collect`, which also fails on 180e0b2 under load. A separate issue tracks it.

### Ruled out

- A second listing for a selection. `decide` already built and listed the suite.
- An empty plan passed to nextest. It exits with status 4.
- Private files in `target/ripple`. That would touch the directory of the baseline, so they go to the temporary directory.

### Not proven

- Without the collection runner, Ripple cannot tell its JUnit report from that of another run that writes the same file at the same time.

## Review Fixes

Two reviews of PR 30 led to these changes.

- `missing` now names every planned test if a run ends without usable results. This covers a run that nextest rejects, an absent or damaged report, an interruption, and a report path that conflicts with the baseline. Before, `missing` was empty.
- `report::compare` compares the plan with the tests in the report directly. It builds attempts only for a run with the collection runner, and it builds the verdicts once.

### Proof

- `a_run_that_nextest_rejects_names_every_planned_test_as_missing` runs the built binary with `--test-threads=0`. It failed before the fix with `missing: []`. New assertions in three other tests of `run_command.rs` failed for the same reason.
- `cargo nextest run -p cargo-ripple`: 235 of 235 passed. This includes the tests of missing, unexpected, retried, and bypassed attempts.

### Deferred

- rpl-s1h3j8: a plan above Linux's argument limit cannot start.
- rpl-zgqqw6: a JUnit report below a side file of the baseline, a named pipe as the destination, and a tool configuration that the caller names `ripple`.

`collect --full` shares all of these gaps.
