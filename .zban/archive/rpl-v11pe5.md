---
title: Identify the tests eligible for a nextest run
status: done
type: feature
parent: rpl-9ybw0t
created_at: 2026-12-24T21:48:06Z
closed_at: 2026-12-25T08:33:38Z
---

Collection, selection, and execution need the same inventory. Two test binaries may contain tests with identical names. An explicit filter must respect the requested profile.

See [ADR-NEXTEST, ADR-EXACT-EXECUTION, REQ-COLLECTION-RESULTS](../docs/collection.mara.md), [REQ-TEST-SCOPE](../docs/selection.mara.md).

- [x] Read the nextest JSON inventory. Preserve the package, binary ID, and test name.
- [x] Compare the eligible set with real nextest runs across packages, targets, ignored tests, profiles, and combined filtersets.
- [x] Distinguish a test excluded by a filter from one removed from the workspace. Report incomplete discovery.

- [x] Give two binaries a case named `read` and exclude a third binary in a named profile. Check profile and explicit exclusions against nextest. Combine the user's eligible set with a plan for just one `read` case.

- [x] Reproduce [RISK-STALE-INVENTORY](../docs/background.mara.md). List a binary under a filter that skips all its cases. Confirm that complete discovery still finds the cases. A discovery error must never become an empty suite.

## Summary of Changes

`Nextest::discover` lists the requested build twice. The complete inventory keeps every binary path and case. The eligible set applies the profile and user filters. `TestSuite::presence` reports a test as eligible, excluded, or absent. `TestSuite::plan` keeps selected tests that are eligible, and `run_command` runs exactly those tests.

Proof: `pnpm run checks` passed with 11 tests on nextest 0.9.152. `crates/cargo-ripple/tests/nextest_discovery.rs` compares 12 combinations of packages, targets, profiles, ignored tests, and filters with the JUnit report from the direct nextest run. It also covers three binaries with a `read` test, a renamed binary, failed and incomplete discovery, unusual names, and a plan of 2,004 tests. The Mara comparison with 55ab5f4 found no lost checks or tests.

Mara: added ADR-TWO-INVENTORIES. ADR-EXACT-EXECUTION gained a test. REQ-TEST-SCOPE stays Draft because coverage and path selection do not exist yet. REQ-COLLECTION-RESULTS and REQ-EXECUTED-SET also stay Draft.

Limits: a test is absent when the requested package, target, or feature options leave it out. List the whole workspace before treating absence as deletion. A plan of tens of thousands of tests can exceed Linux's total argument limit. The run then fails to start.

Ruled out:

- One `-E` option for a large plan. Linux rejects an argument of 128 KiB or more.
- Reapplying the user's filters at execution. A partition would drop planned tests.
- Nextest's libtest JSON as test evidence. It drops the binary kind and leaves backslashes unescaped.

Review found three gaps. A second listing could lose a case, a plan could run under another profile, and replacing the filters could discard `--nocapture`. Each regression failed against the original implementation. Discovery now checks both inventories, except for cases hidden by an explicit nextest skip. `TestPlan::run_command` uses the request that established eligibility and preserves the test harness capture option. `pnpm run checks` passed all 14 tests on nextest 0.9.152.
