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
