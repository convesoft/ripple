<a id="01MAN07Q4F4V7KCVT9W3KE4ZMC"></a>

## Collect coverage only on request

| Type | Decision |
| --- | --- |
| ID | ADR-EXPLICIT-COLLECTION |
| Status | Accepted |
| Contributes to | [GOAL-FOCUSED-TESTS](product.mara.md#01MAN0664NQS8MCDD26R0PZBJ7) |
| Justifies | [REQ-FULL-COLLECTION](#01MAN07Q509VCBRS0M3FMN8QZW) |
| Justifies | [REQ-DIFF-COLLECTION](#01MAN07Q56SNJGRH3M0TEGD9B7) |
| Justifies | [REQ-READ-ONLY](baseline.mara.md#01MAN0892VPGBYFAW1ZZRW3PVH) |

A baseline records which Rust items each test exercised, their hashes, and the build and test settings. Only `cargo ripple collect` updates it.

For example, start with `cargo ripple collect --full` and edit `search`. If you use `cargo ripple run` twice, both runs select the tests for that edit. Neither run records new coverage. After you commit the change, use `cargo ripple collect --diff` to refresh the affected tests.

Mara can collect in its main checkout and copy the baseline to worktrees. CI can collect nightly for each architecture and let pull requests reuse that work. Automatic collection would add instrumentation and writes to the edit cycle. Revisit an opt-in mode after measuring its cost for standalone users.

---

<a id="01MAN07Q4R8EVCPAPNX7X2BVP3"></a>

## Let cargo-nextest schedule and run tests

| Type | Decision |
| --- | --- |
| ID | ADR-NEXTEST |
| Status | Accepted |
| Contributes to | [GOAL-FOCUSED-TESTS](product.mara.md#01MAN0664NQS8MCDD26R0PZBJ7) |
| Justifies | [REQ-TEST-SCOPE](selection.mara.md#01MAN06ZBRWNE7Q7225458V7JV) |
| Justifies | [REQ-ATTRIBUTION](#01MAN07Q5Q8C5GYXP0QBGJARSX) |
| Justifies | [REQ-COLLECTION-RESULTS](#01MAN07Q6HV25N7DW6KYCTXSMC) |

Require cargo-nextest. Use its [JSON inventory](https://nexte.st/docs/machine-readable/list/) to identify tests and [filtersets](https://nexte.st/docs/filtersets/) to express selections. Nextest runs each test in its own process. The standard Rust test runner can run several tests in one process, so their coverage counters would be shared.

During collection only, insert a [target runner](https://nexte.st/docs/features/target-runners/) between nextest and the test binary. This shim gives each attempt a separate destination for its LLVM profiles. It passes discovery calls through without recording a test. For ordinary runs, pass the exact selection to nextest as a filterset. Preserve the active profile, scheduling, retries, and reporting.

Changing just the default profile can miss a named profile with its own filter. In a check with nextest 0.9.152, an explicit `-E 'none()'` excluded every test under both profiles.

Embedding `nextest-runner` would tie Ripple to an [internal API](https://nexte.st/docs/stability/). [Wrapper scripts](https://nexte.st/docs/configuration/wrapper-scripts/) require experimental opt-in and can bypass the target runner. Setup scripts operate on groups of tests and cannot isolate individual attempts. Revisit the shim if nextest offers a stable way to set and report a profile destination per attempt.

---

<a id="01MAN07Q509VCBRS0M3FMN8QZW"></a>

## Build a baseline for the requested suite

| Type | Requirement |
| --- | --- |
| ID | REQ-FULL-COLLECTION |
| Status | Draft |
| Contributes to | [GOAL-TRUST](product.mara.md#01MAN06650NNJJYQSNCCFY5PRB) |

On `collect --full`, Ripple instruments a separate build and runs every eligible test. It records coverage against the inputs the build used. Collection in a Git checkout requires a clean working tree. A workspace without Git needs no commit.

---

<a id="01MAN07Q56SNJGRH3M0TEGD9B7"></a>

## Refresh only tests that need new coverage

| Type | Requirement |
| --- | --- |
| ID | REQ-DIFF-COLLECTION |
| Status | Draft |
| Contributes to | [GOAL-FOCUSED-TESTS](product.mara.md#01MAN0664NQS8MCDD26R0PZBJ7) |

With a compatible baseline, `collect --diff` collects the selected tests, including new tests and those with known coverage gaps. Keep the original hashes and coverage for untouched tests. Drop a test only when the inventory confirms its removal. Exclusion by a filter does not establish removal.

If the baseline cannot support an incremental refresh, refuse the update and explain how to collect in full.

---

<a id="01MAN07Q5DCXD142M4D2924AP8"></a>

## Instrument crates that can compile local code

| Type | Requirement |
| --- | --- |
| ID | REQ-INSTRUMENTATION |
| Status | Draft |
| Contributes to | [GOAL-FOCUSED-TESTS](product.mara.md#01MAN0664NQS8MCDD26R0PZBJ7) |

Keep instrumentation for workspace members, path dependencies, vendored sources, and their direct and transitive dependents. Skip registry and Git dependencies only when they cannot compile local code. Preserve the user's compiler wrappers. Exclude generated files in build output directories from the source index.

---

<a id="01MAN07Q5Q8C5GYXP0QBGJARSX"></a>

## Attribute child processes to the test that started them

| Type | Requirement |
| --- | --- |
| ID | REQ-ATTRIBUTION |
| Status | Draft |
| Contributes to | [GOAL-FOCUSED-TESTS](product.mara.md#01MAN0664NQS8MCDD26R0PZBJ7) |

Give each nextest attempt its own `LLVM_PROFILE_FILE` destination. Record the hits from the test process and its instrumented descendants under the same test. Include copies of workspace executables that inherit the variable. Map LLVM source locations to the Rust items the test exercised. A hit in a shared library alone does not establish which executable started. Keep retry attempts separate.

---

<a id="01MAN07Q671KXXM8ESAWZ15Z11"></a>

## Retain usable profiles and report gaps

| Type | Requirement |
| --- | --- |
| ID | REQ-PROFILE-RECOVERY |
| Status | Draft |
| Contributes to | [GOAL-TRUST](product.mara.md#01MAN06650NNJJYQSNCCFY5PRB) |
| Mitigates | [RISK-LOST-CHILD](#01MAN07Q6TW2RXSXNXZ7911TGZ) |

If a restrictive umask makes a staged profile unreadable, restore owner read access only to Ripple's own staged file. If any profile is corrupt, keep the usable hits and mark the test's coverage incomplete. If none are usable, report missing coverage. Keep selecting a test with missing or incomplete coverage whenever it is eligible.

---

<a id="01MAN07Q6HV25N7DW6KYCTXSMC"></a>

## Account for every test before saving coverage

| Type | Requirement |
| --- | --- |
| ID | REQ-COLLECTION-RESULTS |
| Status | Draft |
| Contributes to | [GOAL-TRUST](product.mara.md#01MAN06650NNJJYQSNCCFY5PRB) |

Match each expected test to a completed run and a coverage outcome before publishing a baseline. A completed test can have missing coverage. A missing result from the runner cannot count as a completed test. If a runner conflict or wrapper prevents attribution, stop and identify the conflict or missing tests.

Never publish a baseline with no usable coverage for a nonempty suite. Refuse the write unless the refresh can report the same known gaps with nothing to update.

---

<a id="01MAN07Q6TW2RXSXNXZ7911TGZ"></a>

## A child can disappear from a passing test's coverage

| Type | Risk |
| --- | --- |
| ID | RISK-LOST-CHILD |
| Status | Accepted |
| Kind | Operational |
| Threatens | [GOAL-TRUST](product.mara.md#01MAN06650NNJJYQSNCCFY5PRB) |

A process can discard `LLVM_PROFILE_FILE`, replace itself with `exec`, or die before it writes a profile. Its parent can still leave valid coverage. Ripple cannot infer every missing child from those profiles. Mara's signal tests need a name filter even when other processes in the same test report coverage.
