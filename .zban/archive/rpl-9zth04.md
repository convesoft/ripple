---
title: Refresh affected coverage without discarding earlier evidence
status: done
type: feature
parent: rpl-9ybw0t
blocked_by:
  - rpl-ebp9en
created_at: 2026-12-24T21:48:51Z
closed_at: 2026-12-25T15:00:52Z
---

An incremental collection can rerun only tests that already lack coverage. The caller needs to know whether the refresh stored anything, succeeded unchanged, or refused to replace the baseline.

See [ADR-EXPLICIT-COLLECTION, REQ-DIFF-COLLECTION, REQ-EXECUTED-SET](../docs/collection.mara.md), [ADR-REFRESH-POINT, REQ-REFRESH-OUTCOME, REQ-PUBLISH-BASELINE](../docs/baseline.mara.md), [REQ-EXIT-STATUS](../docs/interface.mara.md).

- [x] Run `cargo ripple collect --diff` over successive changes. Check updated coverage, preserved hashes for untouched tests, filtered tests, and confirmed removals.
- [x] Separate the revision checked from the revisions used for coverage. Check an equivalent refresh without Git.
- [x] Distinguish a refresh of unchanged gaps from a write with gaps, a new loss of coverage, a test failure, and a refusal. Verify the reported baseline identity and preserved data after failures.

- [x] Start at A. At B, change an input outside Rust coverage and refresh. Retain an unaffected test from A. At B and after a narrow edit at C, verify that the input from B no longer widens selection. Repeat without Git.
- [x] Force a full collection with an input whose impact cannot be bounded. Require the report to name the path. On failure, verify that both the comparison point and previous coverage survive.
- [x] Check an empty plan and unchanged known gaps. Require status 0 and a current comparison point without rewriting the origins of untouched coverage. Refuse a filter that omits an affected test.

- [x] Under a profile that excludes the performance binary, refresh a single case with a namesake in another binary. Compare the plan with nextest's report. For an unexpected or missing case, verify that the previous snapshot remains byte-for-byte intact.

- [x] Reproduce [RISK-STALE-INVENTORY](../docs/background.mara.md). Compare a filtered, a skipped, and a deleted binary. Verify that only confirmed removals lose stored coverage. A renamed binary must refresh without passing its stale ID to nextest.

## Summary of Changes

`cargo ripple collect --diff` refreshes the affected tests of a compatible baseline. One plan gives each eligible or stored test one verdict: rerun, retain, remove, or hidden. `collect --full` uses the same plan without stored tests. A hidden test refuses the whole refresh. An incompatible baseline or an unbounded change runs the full eligible suite through the same plan.

- `decision::Compared` serves `decide` and `collect --diff`. The caller supplies the listing, so a refresh compiles only the instrumented build. The collection takes over the snapshot, the context, and the suite.
- `selection.rs` keeps the only selection rule. A refresh adds the stored tests that the request excludes to the tests that it judges, so path rules reach them too.
- The report has the new fields `ran`, `retained`, `removed`, `fallback_paths`, `reasons`, and `hidden`, and the causes `missing-baseline` and `hidden-tests`. It stays at version 1. The database format did not change.

The work found two ways to take an existing test for a deleted one:

- Nextest leaves binaries out of a listing under `--platform-filter` without saying so. Ripple now treats the option as a filter, so the complete inventory has every binary.
- A request with other packages or targets than the baseline builds fewer tests. Ripple then lists the whole workspace with the same features, as ADR-TWO-INVENTORIES asks, before it removes a test. This can replace a program that the tests start, so Ripple builds the requested suite again afterwards.

Implements REQ-DIFF-COLLECTION, REQ-REFRESH-OUTCOME, and REQ-EXECUTED-SET, which stay Draft until the maintainer accepts them. Text changed in ADR-COLLECT-REPORT, ADR-REFRESH-POINT, and REQ-DIFF-COLLECTION.

Proof: `cargo nextest run -p cargo-ripple --test diff_collection` passes 15 cases against the built binary, four of them with and without Git. A log that the fixture writes shows which tests ran. Each refusal compares the baseline file byte for byte. Seven deliberate faults in the new code each made at least one case fail. `pnpm run checks` passes.

Ruled out:

- A second copy of the decision in `collect`. It would have to repeat how the baseline and the workspace are compared.
- Widening `Configuration::matches` to the complete inventory for every command. `select` and `run` must stay within the request.
- Treating an absent test as deleted if the request builds fewer packages.

Limits:

- The search of the whole workspace uses `--all-targets`. If a target does not build, for example a benchmark that needs a nightly compiler, the refresh fails and removes nothing.
- A new, renamed, or deleted test file affects its whole package and the packages that depend on it. This is the selection rule of ADR-CHANGE-EFFECTS.
