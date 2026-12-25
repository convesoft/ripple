---
title: Collect a full nextest baseline on request
status: done
type: feature
parent: rpl-9ybw0t
blocked_by:
  - rpl-1mt9y0
  - rpl-7dn1w8
created_at: 2026-12-24T21:48:51Z
closed_at: 2026-12-25T12:27:35Z
---

A developer needs a first baseline before any selection. Collect from the actual build inputs. Leave any cargo-affected database alone.

See [ADR-EXPLICIT-COLLECTION, REQ-FULL-COLLECTION, REQ-COLLECTION-RESULTS](../docs/collection.mara.md), [REQ-PUBLISH-BASELINE, REQ-REFRESH-OUTCOME](../docs/baseline.mara.md).

- [x] Run `cargo ripple collect --full` in a disposable clean checkout and a workspace without Git. Verify the eligible suite and inspect the resulting snapshot.
- [x] Record individual gaps alongside usable coverage. Refuse to replace an existing baseline if a nonempty collection yields no usable coverage.
- [x] Exercise a dirty checkout, build failure, failed test, missing result, and interrupted collection. Compare the previous bytes and check the status, reason, and recovery action.

## Shared contracts

Build a `baseline::Baseline` from the workspace snapshot and `TestCoverage::of`. Publish it against the identity read before the build ([ADR-EVIDENCE-IDENTITY](../docs/baseline.mara.md)).

Return a `report::Report` and list `collect` and the `child-coverage` feature in `capabilities` ([ADR-RESULT-OUTCOME, ADR-BUILD-IDENTIFIER](../docs/interface.mara.md)).

## Summary of Changes

`cargo ripple collect --full` builds with instrumentation, runs the eligible suite, and publishes a baseline. `src/collect.rs` joins the existing parts and derives the report and the exit status from one enum of causes. `src/interrupt.rs` ends a collection in order after SIGINT or SIGTERM. `capabilities` lists `collect` and `child-coverage`.

Implements REQ-FULL-COLLECTION, REQ-PUBLISH-BASELINE, REQ-REFRESH-OUTCOME, and REQ-COLLECTION-RESULTS for a full collection. New Draft decisions: ADR-COLLECTION-INPUTS, ADR-INTERRUPTION, ADR-COLLECT-REPORT.

Proof: `NX_DAEMON=false NX_USE_LOCAL=true pnpm run checks` passed with 172 tests, 10 of them in `tests/full_collection.rs`. Each of these variants made at least one of those 10 fail: publishing without usable coverage, after a failed test, after an input changed, from a dirty checkout, or over a replaced baseline. So did ignoring untracked files, leaving signals unhandled, recording the context before Cargo writes the lockfile, leaving `target` unmarked, and letting nextest write to standard output.

Rejected approaches:

- Reading the context before Cargo resolves the dependencies, with an exception for the lockfile afterwards. Reading it after `BuildConfig::prepare` needs no exception.
- Reading only the header of the previous baseline. A damaged baseline would then be found only after the whole run, and the comparison of the coverage needs the tests.
- Passing options that Ripple does not know to every tool. The build could then differ from the listing.
- Always passing SIGINT on. After Ctrl-C, nextest would get it twice and kill the tests at once.

An untracked baseline inside the checkout, for example from `--baseline`, makes the next collection refuse the checkout. rpl-9159me covers that.

## Review Round 1

- `src/process.rs` replaces `src/interrupt.rs`. It owns every tool of a collection, runs each in its own process group, and stops the group after a signal. Its watch ends with the collection.
- The options for nextest are checked once, before anything reads a workspace. All parts take the manifest from `Nextest::manifest_path`.
- New refusals: `no-tests` for a suite without tests, `conflicting-report` for a JUnit report over the baseline, and `changed-inputs` for a commit during the run.
- An interruption cancels a collection that still waits for the baseline's lock.
- If the result cannot be written, the message says that the baseline is new.
- One enum of causes holds the details of each cause and its outcome. One conversion gives the stored gaps and the reported losses.

This reverses two earlier choices. SIGINT is now always passed on, since the terminal no longer reaches the tools. An empty suite no longer succeeds.

Rejected: a subreaper or a control group to reach the tests of a killed nextest.

## Review Round 2

- In the foreground of a terminal, the tools share Ripple's process group again, so they can use the terminal. Elsewhere each keeps its own group. After Ctrl-C, Ripple does not repeat the signal that the terminal already sent.
- Ripple waits for a tool only after the last signal to its group.
- The report check covers hard links, a linked lock file, and SQLite's side files. It runs again right before nextest starts.
- The interruption tests cover a first collection again, and a test shows that Ripple reads Cargo's messages to the end after an invalid one.

This reverses the round 1 choice of a group for each tool in every case. A terminal stopped such tools when they asked for input.

Rejected: `tcsetpgrp` and other job control. Finding out with a signal whether a group is empty does not work before its leader is waited for, so Ripple reads the groups in `/proc`.
