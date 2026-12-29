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

Mara can collect in its main checkout and copy the baseline to worktrees. CI can collect nightly for each architecture and let pull requests reuse that work. A copied baseline works in the worktree at once. The first collection there still builds every dependency again, in the build directory that Ripple keeps for coverage.

Use `collect --diff` in place of `run` on a committed edit, and not as an extra step after it. It needs a checkout without uncommitted changes. When it accepts the update, it runs the tests that `run` would select, and the next selection starts from this commit. Choose it in these cases:

- `status` or `select` reports the baseline as incompatible, for example after a change to `Cargo.lock`. Each `run` then takes the full suite until you collect again. `collect --diff` takes it once. If the change also deleted a test that the baseline holds, `collect --diff` refuses before it runs anything, and you need `collect --full`.
- Several small edits follow on one branch, and the tests that each `run` repeats take longer than reading their coverage.

For an ordinary commit, `run` is faster. A refresh reads the coverage of each test that ran, and it stores nothing if a test fails.

`run` does not refresh the baseline, not even as an option. An ordinary run records no coverage, so its tests would have to run again to count. In Mara on 2026-12-29, `run` and then `collect --diff` for five small edits took 249 s, `collect --diff` alone 157 s, and `run` alone 117 s.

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

Ripple does not reorder the tests to show a failure sooner. In Mara on 2026-12-29, about 7.5 s passed for the build and the selection before any test started. For 14 seeded faults, a simulation put the first failure on average 2.3 s after that with nextest's order, and 1.1 to 1.2 s with each of three other orders: the shortest tests first, those that cover the fewest functions first, and those with the largest share of coverage in the changed file first. All three showed one fault 4 to 5 s later. Real runs of four faults agreed with the simulation within 1.5 s. In real runs, starting the shortest tests first made a passing full suite take 33.2 s instead of 23.8 s. The issue `rpl-d7k4qh` holds the measurements and says how to repeat them. Revisit this if the time before the first test falls well below 7.5 s, or if CI needs a faster first failure.

Embedding `nextest-runner` would tie Ripple to an [internal API](https://nexte.st/docs/stability/). [Wrapper scripts](https://nexte.st/docs/configuration/wrapper-scripts/) require experimental opt-in and can bypass the target runner. Setup scripts operate on groups of tests and cannot isolate individual attempts. Revisit the shim if nextest offers a stable way to set and report a profile destination per attempt.

---

<a id="01MAN07Q509VCBRS0M3FMN8QZW"></a>

## Build a baseline for the requested suite

| Type | Requirement |
| --- | --- |
| ID | REQ-FULL-COLLECTION |
| Status | Accepted |
| Contributes to | [GOAL-TRUST](product.mara.md#01MAN06650NNJJYQSNCCFY5PRB) |

On `collect --full`, Ripple instruments a separate build and runs every eligible test. It records coverage against the inputs the build used. Collection in a Git checkout requires a clean working tree. A workspace without Git needs no commit.

---

<a id="01MAN07Q56SNJGRH3M0TEGD9B7"></a>

## Refresh the whole baseline while reusing valid coverage

| Type | Requirement |
| --- | --- |
| ID | REQ-DIFF-COLLECTION |
| Status | Accepted |
| Contributes to | [GOAL-FOCUSED-TESTS](product.mara.md#01MAN0664NQS8MCDD26R0PZBJ7) |
| Mitigates | [RISK-REPEATED-CHANGES](background.mara.md#01MAP10F11CWP1BBWFG9S1DM5B) |
| Mitigates | [RISK-STALE-INVENTORY](background.mara.md#01MAP1A75X95VC9BVN3ZTNFYKK) |

For a compatible baseline, `collect --diff` collects the selection, including new tests and tests with known coverage gaps. Preserve the hashes and coverage of unaffected tests.

Remove stored coverage only when complete discovery for the relevant scope confirms removal. A filtered list, a skipped binary, or a failed discovery cannot establish removal. Absence confirms removal only if the baseline is compatible, because an equal context proves that the request builds the same packages, targets, and features. The complete inventory of that request must then lack the test. In every other case, the test can still exist outside the request, so never remove it.

If the requested scope excludes tests that need a refresh, refuse the update and explain how to include them. If changed inputs require a full collection, run the full eligible suite and report which paths caused the fallback. An incompatible baseline requires one too, and the report then names the inputs that differ. Respect the user's exclusions in both cases. Every stored test needs a refresh in a full collection, so refuse it if the request excludes one of them, or if the baseline is incompatible and the build lacks one.

If no test needs a refresh, run none and advance the comparison point.

Advance the comparison point for the whole baseline only after every affected test has a result and all checks pass. If the baseline is missing, unreadable, or in an unsupported format, refuse the update. Preserve existing data and explain how to collect in full.

---

<a id="01MAN07Q5DCXD142M4D2924AP8"></a>

## Instrument crates that can compile local code

| Type | Requirement |
| --- | --- |
| ID | REQ-INSTRUMENTATION |
| Status | Accepted |
| Contributes to | [GOAL-FOCUSED-TESTS](product.mara.md#01MAN0664NQS8MCDD26R0PZBJ7) |

Keep instrumentation for workspace members, path dependencies, vendored sources, and their direct and transitive dependents. Skip registry and Git dependencies only when they cannot compile local code. Preserve the user's compiler wrappers. Exclude generated files in build output directories from the source index.

---

<a id="01MAQGACHAKG02PEWA1GJQWJBB"></a>

## Show a collection the declared files that tests find beside their programs

| Type | Requirement |
| --- | --- |
| ID | REQ-RUNTIME-FILES |
| Status | Accepted |
| Contributes to | [GOAL-INTEGRATION](product.mara.md#01MAN066597S07J0H47SE1TGH7) |
| Contributes to | [GOAL-TRUST](product.mara.md#01MAN06650NNJJYQSNCCFY5PRB) |

An ordinary build and an instrumented one lie in different directories. A test that finds a file by its place beside a built program must find the same file in both.

If a path declared under `runtime` or `built` lies below the ordinary target directory, the instrumented programs find that file at the same relative place before any test starts. With `target/tool-1.0/tool` declared, `../tool-1.0/tool` leads from the directory of the ordinary `target/debug/app` and of its instrumented counterpart to the same file. This also holds for a directory of a `--target`, for a file beside a program, and for a test that starts from the place of its own binary.

A declared path that does not exist is absent from the instrumented directory too. So is a path that an earlier collection placed and that is no longer declared.

If the build itself puts something at the place of a declared path, refuse the collection before any test starts. Name the declaration and the place, and say how to go on.

Placing the files writes nothing into the ordinary target directory. The placed files are no workspace changes, do not make a checkout dirty, and add no coverage.

---

<a id="01MAQGACHACWPTC44NSD6M9DD6"></a>

## Link declared files into the private build directory

| Type | Decision |
| --- | --- |
| ID | ADR-RUNTIME-LINKS |
| Status | Accepted |
| Enforcement | behavioral |
| Contributes to | [GOAL-TRUST](product.mara.md#01MAN06650NNJJYQSNCCFY5PRB) |
| Justifies | [REQ-RUNTIME-FILES](#01MAQGACHAKG02PEWA1GJQWJBB) |

Each declared path below the ordinary target directory gets one symbolic link at the same relative path in the instrumented one. Each declaration names a single file, so a link never leads to a directory. For a path under `runtime`, the baseline holds a digest of the file, so a test sees the content that a later `select` compares. The target of a link is absolute, because a test can hard-link or move it.

Cargo keeps programs in the target directory and test binaries in the build directory, which is the same directory by default. Ripple uses one private directory for each, so it links a path into both. The ordinary target directory is the one that `--target-dir` names, or else the one that Cargo reports. If a declaration goes up again with `..` or reaches the target directory only through a link, its file gets the place of the directory that the path resolves to, or no link if that directory lies elsewhere.

A collection takes these steps:

1. Take an exclusive lock on the private build directory and hold it until the tests have ended. Another collection there would otherwise remove a link that a running test needs, or replace a program that it starts. A waiting collection says so and ends on SIGINT or SIGTERM.
2. Remove every link that an earlier collection made. A build script could otherwise write through it into the ordinary file.
3. Build.
4. Refuse if anything lies at the place of a declared path, whether or not the ordinary file exists. Otherwise create the links.
5. List and run the tests.

`links.json` in the private directory names the links and directories that Ripple made. It is written before the first of them, so a killed collection leaves none unrecorded. Ripple removes a link only if it still has the recorded target, and a directory only if it is empty. It follows no link on the way to either. If the record names a path outside the two directories that hold the links, Ripple removes nothing and refuses the collection until someone removes the private directory.

A baseline whose files would take the place of the lock, the record, or another private file of the build is refused before the build. Its publication could otherwise wait for the lock that the collection holds itself.

A refusal protects the baseline. If the test saw the build output instead, the stored digest would describe another file. An ordinary build replaces such a file too, so its declaration would make the baseline useless after the next build.

The links and the record lie in the private directory, so placing them writes nothing outside it. A test that writes through a link changes the ordinary file, as it does in an ordinary run.

Limits:

- A test can still miss a file that is not declared. If a program needs the files around it, declare each of them.
- Nextest starts Cargo again to list and run the tests. If a build script writes to the place of a declared path only then, it writes through the link into the ordinary file. If that changes the content of a `runtime` file, the collection stores nothing, because an input changed. For a file under `built`, nothing notices it.
- If a test creates a file at the place of a declared path beside its binary, the next collection meets that file and ends with `setup-failed`. Remove the file that the error names, then collect again.

Rejected alternatives:

- An option that lets the caller choose the build directory, such as `--build-dir`. Cargo and Ripple would then write into a directory that someone else also controls. Reviews of two versions found ways to lose files of the caller and to store evidence about other files than the tests saw.
- Copies would cost time and space for large programs. A copy also stays as it was if the ordinary file changes during the run.
- Keeping the build output and reporting it would store a digest that does not describe what the test saw.

---

<a id="01MAQNGDKRMY7HY58BXFQ5ER9J"></a>

## Link files that the workspace builds without comparing them

| Type | Decision |
| --- | --- |
| ID | ADR-BUILT-FILES |
| Status | Accepted |
| Enforcement | behavioral |
| Contributes to | [GOAL-FOCUSED-TESTS](product.mara.md#01MAN0664NQS8MCDD26R0PZBJ7) |
| Contributes to | [GOAL-INTEGRATION](product.mara.md#01MAN066597S07J0H47SE1TGH7) |
| Justifies | [REQ-RUNTIME-FILES](#01MAQGACHAKG02PEWA1GJQWJBB) |
| Justifies | [REQ-CONTEXT](baseline.mara.md#01MAN0892BGT3V8GBS6Q82RV8S) |

`built` in the `ripple` table lists files that the workspace builds itself and that tests find beside their programs. A collection links them as ADR-RUNTIME-LINKS describes for `runtime`, but no command compares them. Mara declares its Node addon and a rule for the sources of the addon:

```toml
[workspace.metadata.ripple]
version = 1
built = ["target/debug/libmara_node.so"]

[[workspace.metadata.ripple.rule]]
paths = ["crates/mara-engine/src/**", "crates/mara/src/**", "crates/mara-node/**"]
filterset = "binary_id(=mara::hosts)"
```

The addon is built from the code under test, and two builds of one commit differ. As a `runtime` file it made every baseline incompatible after each build.

A change that shows only in a built file selects no test. Write a path rule that selects the tests of the file when its sources change. Ripple does not check that such a rule exists.

- The content of the file, its absence, and a new build of it leave a baseline usable, select no test, and stop no collection.
- The list is part of the context. Each entry adds the input `built:<path>` with the value `declared`, so adding or removing one makes the baseline incompatible. The tests of a baseline collected before the change could have taken another way through the code.
- An entry is a path from the reported root, or an absolute path. It must lead down from the target directory that Cargo reports or that `--target-dir` names, without a `..` below it. Ripple refuses any other path, because it could not link it. `runtime` is for a file that Ripple should compare. A file that is absent does not change the answer.
- `built` and `runtime` must not name the same path. Ripple refuses that too. Both refusals are errors in the configuration, so every command that reads it reports them.
- If the request moves the target directory with `--target-dir`, a file below the usual one gets no link. An ordinary run does not find it beside its programs either.

Limits:

- A collection without the file describes tests that did not find it. The baseline stays usable once the file exists, so build the file before you collect.
- A file that Git tracks is an input of the workspace wherever it lies. Do not track a built file.

Rejected alternatives:

- Treating a changed `runtime` file as a changed path, so that a rule names its tests. Two builds of one commit differ, so those tests would run on nearly every selection.
- Checking that a rule covers the sources. Ripple does not know which sources a file is built from.
- A new version of the configuration format. Nothing has been released, and a build that lacks the key rejects it by name.

---

<a id="01MAN07Q5Q8C5GYXP0QBGJARSX"></a>

## Attribute child processes to the test that started them

| Type | Requirement |
| --- | --- |
| ID | REQ-ATTRIBUTION |
| Status | Accepted |
| Contributes to | [GOAL-FOCUSED-TESTS](product.mara.md#01MAN0664NQS8MCDD26R0PZBJ7) |

Give each nextest attempt its own `LLVM_PROFILE_FILE` destination. Record the hits from the test process and its instrumented descendants under the same test. Include copies of workspace executables that inherit the variable. Map LLVM source locations to the Rust items the test exercised. A hit in a shared library alone does not establish which executable started. Keep retry attempts separate.

---

<a id="01MAN07Q671KXXM8ESAWZ15Z11"></a>

## Retain usable profiles and report gaps

| Type | Requirement |
| --- | --- |
| ID | REQ-PROFILE-RECOVERY |
| Status | Accepted |
| Contributes to | [GOAL-TRUST](product.mara.md#01MAN06650NNJJYQSNCCFY5PRB) |
| Mitigates | [RISK-LOST-CHILD](#01MAN07Q6TW2RXSXNXZ7911TGZ) |

If a restrictive umask makes a staged profile unreadable, restore owner read access only to Ripple's own staged file. If any profile is corrupt, keep the usable hits and mark the test's coverage incomplete. If none are usable, report missing coverage. Keep selecting a test with missing or incomplete coverage whenever it is eligible.

---

<a id="01MAN07Q6HV25N7DW6KYCTXSMC"></a>

## Account for every test before saving coverage

| Type | Requirement |
| --- | --- |
| ID | REQ-COLLECTION-RESULTS |
| Status | Accepted |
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

---

<a id="01MAP10ZWWEBGXWE2T5MHMD5NK"></a>

## Keep the selection within the requested nextest suite

| Type | Decision |
| --- | --- |
| ID | ADR-EXACT-EXECUTION |
| Status | Accepted |
| Contributes to | [GOAL-TRUST](product.mara.md#01MAN06650NNJJYQSNCCFY5PRB) |
| Justifies | [REQ-TEST-SCOPE](selection.mara.md#01MAN06ZBRWNE7Q7225458V7JV) |
| Justifies | [REQ-COLLECTION-RESULTS](#01MAN07Q6HV25N7DW6KYCTXSMC) |
| Justifies | [REQ-RUN-PLAN](selection.mara.md#01MAN06ZCKEKQ5B22QH9RX7SWJ) |
| Justifies | [REQ-EXECUTED-SET](#01MAP154GYZHCS0TBTJ73SC56G) |

Let nextest determine the eligible suite under the active profile and user filters. A full collection runs that suite. A refresh or ordinary run intersects Ripple's selection with the eligible tests.

Pass the resulting identities as one exact restriction to nextest. A named profile can override a generated default filter. Adding another `-E` to the user's expressions can widen the run. Matching test names alone can include a test from another binary.

Check the identities that ran against the plan, even when both sets have the same size. A runner that silently substitutes one test for another can leave a passing test report and incomplete coverage.

---

<a id="01MAP58CXMVTDTY0ME5R9D4A6B"></a>

## Compare the complete inventory with the eligible tests

| Type | Decision |
| --- | --- |
| ID | ADR-TWO-INVENTORIES |
| Status | Accepted |
| Contributes to | [GOAL-TRUST](product.mara.md#01MAN06650NNJJYQSNCCFY5PRB) |
| Justifies | [REQ-TEST-SCOPE](selection.mara.md#01MAN06ZBRWNE7Q7225458V7JV) |

Ask nextest for two inventories. The complete one omits the user's filters and ignores the profile's default filter. The eligible one applies both. Compare them to tell an excluded test from one that is no longer built. A filtered inventory alone lists no cases for a binary it skips.

Both inventories cover the packages, targets, and features the caller requests. A test outside that build is absent, even if it still exists in the workspace. Remove a stored test as deleted only if the baseline is compatible and the complete inventory of the same request lacks the test.

At execution, replace the user's filters with the planned identities and include ignored tests. Discovery has already applied the profile and filters, and applying a partition again would drop planned tests. Keep the profile for its other settings.

Pass a small plan in one `-E` option for each binary. Nextest runs their union, which is the plan because no user expression remains.

Linux limits one argument to 128 KiB, and all arguments and the environment together. Nextest reads a filterset from a file only in its configuration. For a plan above 100 KiB, copy the user's configuration file, add the plan, and pass the copy with `--config-file`. In the copy, the first override of the active profile applies to every platform and has the plan as its `default-filter`. No inherited profile, other override, or tool configuration comes before it, so the plan is the only filter.

Name the active profile with `--profile` in such a run. Nextest prefers this option to `NEXTEST_PROFILE` and to `MIRI_SYSROOT`, which selects `default-miri`. No nextest command reports the profile it picks, so Ripple applies the same order. If a later nextest picks another profile, the run takes the other settings of the profile that Ripple named, but still runs only the plan.

Change nothing else in the copy. Nextest runs setup scripts in the order of the file, so the order of its tables has a meaning. Only the user can read the copy, since the original can be private.

Read the configuration once for each execution. The copy and the check of the JUnit destination use the same content. Nextest itself reads the user's file for a small plan, and tool configurations for any plan, so an edit during the start can still go unnoticed there.

In a run of a large plan, `default()` in the user's own overrides stands for the plan. This differs only if the caller passes `--ignore-default-filter`, since every other planned test already matches the default filter of the profile. Small plans keep `-E` for this reason.

Rejected alternatives:

- Combining the user's expressions with the plan requires parsing nextest's name filters, partitions, and ignored-test options.
- Writing the plan to the `default-filter` of a fixed profile, or to a tool configuration, lets another profile or the user's file replace it.
- A profile of Ripple's own in a tool configuration can inherit from the active one and leaves the user's file alone. Tests and setup scripts would then see its name in `NEXTEST_PROFILE`, so a large plan could behave differently from a small one.
- Passing the user's file as a tool configuration below Ripple's own fails, because nextest accepts experimental features such as setup scripts only from the user's own file.
- Naming a whole binary instead of its tests shortens a full suite, but not a selection. It also runs a test that was added after the listing.
- Several nextest runs would each apply `--max-fail` and setup scripts, and write a separate report.

---

<a id="01MAP154GYZHCS0TBTJ73SC56G"></a>

## Reject a run that differs from its plan

| Type | Requirement |
| --- | --- |
| ID | REQ-EXECUTED-SET |
| Status | Accepted |
| Contributes to | [GOAL-TRUST](product.mara.md#01MAN06650NNJJYQSNCCFY5PRB) |
| Mitigates | [RISK-PROFILE-OVERRIDE](background.mara.md#01MAP10F2WXG4H8WCEKT6PSHJD) |

For `collect` and `run`, compare the plan with the test results reported by nextest. Identify each test by package, nextest binary ID, and test name. Count a retried test once for this comparison and keep its attempts separate for coverage.

Fail on missing or unexpected tests, even when the totals match. Name the missing and unexpected cases. A mismatch or an incomplete execution report prevents publication of a new baseline. Preserve any test failures in the result.

---

<a id="01MAP7GXBYSDEZX71N9D2Y1YV9"></a>

## Check the collection runner against nextest's JUnit report

| Type | Decision |
| --- | --- |
| ID | ADR-RUN-EVIDENCE |
| Status | Accepted |
| Contributes to | [GOAL-TRUST](product.mara.md#01MAN06650NNJJYQSNCCFY5PRB) |
| Justifies | [REQ-COLLECTION-RESULTS](#01MAN07Q6HV25N7DW6KYCTXSMC) |
| Justifies | [REQ-EXECUTED-SET](#01MAP154GYZHCS0TBTJ73SC56G) |

The collection runner records each attempt it starts. Those records alone cannot show that nextest skipped the runner or never finished a test. Read the results from nextest's [JUnit report](https://nexte.st/docs/machine-readable/junit/) and compare the plan, the report, and the runner's records.

If the active nextest profile already writes a JUnit report, read that file. Otherwise add a private destination through a tool configuration file. Accept a report only if this run wrote it. Its UUID must match the run ID that the runner saw.

Install the runner through Cargo's `--config` option, so tests do not inherit it. Nextest would then ignore any runner the user configured. Look for one first, and stop if it applies to a platform under test.

A wrapper script can still bypass the runner. The report then names a test without a runner record. Treat that as an error, even if the test passed.

Rejected alternatives:

- The libtest JSON output needs an experimental variable that tests inherit. It also gives the same name to tests in a library and an executable of one package.
- A private copy of the user's nextest configuration could move the report, but the user would lose the file they asked for.

---

<a id="01MAP7H0K16NWA9CTPGKAR4RP9"></a>

## Identify the programs a test started by their build IDs

| Type | Decision |
| --- | --- |
| ID | ADR-BUILD-IDS |
| Status | Accepted |
| Contributes to | [GOAL-FOCUSED-TESTS](product.mara.md#01MAN0664NQS8MCDD26R0PZBJ7) |
| Justifies | [REQ-ATTRIBUTION](#01MAN07Q5Q8C5GYXP0QBGJARSX) |

An LLVM profile lists the build ID of each program or library that wrote it. A copied executable keeps its ID. Match these IDs with the files from the instrumented build. Export coverage only from the matching files.

A shared library has its own ID. Its hits therefore never count as a start of an executable that also links it.

If a profile names an unknown build ID, its hits cannot be mapped. Keep the other hits and mark the attempt incomplete. Do the same if the test process itself left no profile. Collection stops if a built file has no build ID.

Matching paths or file names would miss copies. Passing every built file to `llvm-cov` for every test would cost more and could not show which program ran.

---

<a id="01MAPBPD5G15MW2A54V7ZZ0756"></a>

## Copy the profiles of an attempt before checking them

| Type | Decision |
| --- | --- |
| ID | ADR-PROFILE-CHECKS |
| Status | Accepted |
| Contributes to | [GOAL-TRUST](product.mara.md#01MAN06650NNJJYQSNCCFY5PRB) |
| Justifies | [REQ-PROFILE-RECOVERY](#01MAN07Q671KXXM8ESAWZ15Z11) |

Open every staged profile before LLVM sees it. `llvm-profdata` from LLVM 23.1 crashes on a file it cannot open, which would lose the hits of every other profile. Restore owner read access only for a regular file that has a single name and the same owner as the attempt directory. A symbolic or hard link can lead to a file of the user or to the profile of another attempt, so leave it alone. Either always counts as a lost profile.

A child that outlives its test can change the attempt directory at any time, so no check of a file there holds until its use. After the run, copy every profile into a new directory inside the session directory, which only the owner can enter. The empty check, the conversion, the merge, and the export read only the copies. Nothing reads the attempt directory again. A process that writes after the copy loses its later hits without notice ([RISK-LOST-CHILD](#01MAN07Q6TW2RXSXNXZ7911TGZ)).

Open the attempt directory without following a link, and look for the mark that the runner left in it before reading a profile. A file system can give a new directory the inode number of a removed one, so the number proves nothing. If another directory took its place, change no permissions there. Copy what is readable and mark the attempt incomplete. If there is no directory to open, the attempt has no usable coverage. Check a profile, change its permissions, and read it through one descriptor. Keep the runner's record beside the directory, so the test's result still counts.

Merge all copies of an attempt at once. If that fails, convert each one alone, drop those that fail, and merge the converted files. An attempt without a corrupt profile therefore needs no extra process. After a failed first merge the attempt is incomplete at best. It has no usable coverage if no profile converts or the second merge fails. LLVM can reject a combination of profiles that it accepts alone.

Give the copies names that Ripple chose. LLVM's input list has no quoting. It skips a name that starts with `#`, trims spaces, splits at a newline, and takes the text before a comma for a weight.

An empty profile holds no hits. If an attempt left only empty or corrupt profiles, it has no usable coverage. LLVM accepts some damaged counters as valid, so Ripple cannot detect every corrupt profile.

These checks cover a process that outlives its test and keeps writing. They do not cover a test that attacks Ripple on purpose. Such a test runs as the same user. It can find the session directory, forge the runner's mark or record, and change the copies, so it can hide its own coverage.

Rejected alternatives:

- `llvm-profdata merge --failure-mode=all` skips corrupt files with a warning. It still crashes on a file it cannot open, and only the text of its warnings would show that hits were lost.
- Links that lead LLVM to the profiles in the attempt directory save the copy. LLVM then opens each file by name after Ripple's checks, and a surviving process can replace or empty it in between.

---

<a id="01MAPJPR6FAN3BGACPRKVES06T"></a>

## Describe the inputs that the build and the tests read

| Type | Decision |
| --- | --- |
| ID | ADR-COLLECTION-INPUTS |
| Status | Accepted |
| Enforcement | behavioral |
| Contributes to | [GOAL-TRUST](product.mara.md#01MAN06650NNJJYQSNCCFY5PRB) |
| Justifies | [REQ-FULL-COLLECTION](#01MAN07Q509VCBRS0M3FMN8QZW) |
| Justifies | [REQ-CONTEXT](baseline.mara.md#01MAN0892BGT3V8GBS6Q82RV8S) |

A collection reads its inputs once Cargo has resolved the dependencies and before it compiles anything. If there was no `Cargo.lock`, Cargo has just written one. The context and the refresh point then hold the lockfile that the build uses, and `status` reports `usable` right after a first collection.

In Git, the checkout must match its commit first. An edited tracked file, a changed submodule, and an untracked input each count as a difference. Ignored files, cache directories, untracked files in the target directory, and the files of the baseline in use do not. Ripple checks again after it reads the inputs, and accepts only a lockfile that was missing before. The next collection refuses that lockfile until the user commits or ignores it.

The files of the baseline are the file that a publication writes, its lock file, its temporary file, and the files that SQLite names after it. Ripple recognizes them by the text of their paths. If `--baseline` names the file through a link, they are the file that the link names and the files beside that one, and the link itself counts as an input. So does any other symbolic or hard link that leads to the baseline. `Cargo.toml` and `Cargo.lock` always count, even if Ripple also uses `Cargo.lock` as the lock file of a baseline named `Cargo`.

After the run, Ripple reads the inputs and the context again. If one differs, the hits can belong to another version of a file, so nothing is stored. This includes a file that a test writes into the workspace, unless an ignore rule covers it. Ripple reads the revision with each snapshot. A commit during the collection counts as a changed input too, since the baseline would otherwise name one commit for tests that ran the code of another.

Collection assumes that nobody edits the workspace while it runs. It detects what two snapshots and the revision can show. A change that is undone before the second snapshot goes unnoticed. So does a change to a file outside the snapshot, such as an ignored file or one outside the root that `include!` reads.

A build script can read a file below the root that no listing holds, such as one that Git ignores. Only the build shows which files these are, so a collection stores their digests after the build and before the run. This covers every symbolic link on the way to a path that the script reads, even if a link leads on to another link. If the script names a directory, the collection stores that the directory exists, and the digest of every file below it except caches, build outputs, and nested `.git` directories. A path that the script names and that does not exist is stored too, so the next comparison notices when it appears. Such a file never makes the checkout differ from its commit. A change to it during the run does not stop the collection. The next comparison finds the change and selects the package of the script. A file that cannot be read counts as absent. Files outside the root stay out.

Ripple leaves out the target directory of the request as [REQ-WORKSPACE-CHANGES](selection.mara.md#01MAN06ZBG5DTM75EK74RT8V5W) describes. The directory can lack a cache mark, for example if only the baseline was restored into it. It can also hold sources, since `--target-dir` accepts any directory. So a collection keeps the inputs there that the previous baseline lists. Ignore rules and cache marks still apply to them. In Git, such a file that is untracked makes the checkout differ from its commit.

An input there counts like any other source. The collection maps hits in it and records the packages that compile it.

Ripple cannot tell any other untracked file there from a build output, even if the compiler reads it. A build script can write a file there that the crate includes. Two limits follow:

- Without Git, a source file inside the target directory is an input only if an earlier baseline lists it. A first collection with the target directory pointed at a directory of sources misses them. Keep sources out of the target directory or track them in Git.
- If a link inside the target directory that is no input is retargeted, the change goes unnoticed. If a link leads to a file there that is no input, the baseline does not record which packages compile through the link.

Cargo can reuse a binary after a symbolic link leads to another file, even if that file is newer than the last build. The hits would then belong to the old file. So before each build in its private directory, a collection deletes the outputs of every compilation there that read a file through a link, if that link changed after the compiler started. The change time of the link shows this. It also deletes those of each package that compiled through a link whose target differs from the one in the previous baseline. Cargo compiles what lacks an output, and then its dependents. The ordinary target directory stays untouched. Two limits follow:

- If only a directory that holds a link was renamed, the link keeps its change time. Without a previous baseline, the collection then reuses the old binary.
- If a link was replaced by an older regular file, only a previous baseline shows it too.

Ripple marks the directory as a cache if it creates it, as Cargo does. A later request with another target directory then leaves it out too.

- Reading the context before Cargo resolves the dependencies stores a missing lockfile. The next `status` then reports `incompatible`.
- Leaving the lockfile out of the comparison would hide a change to a dependency.
- Leaving out what a link leads to, or each link that leads to the baseline, can hide an edit to a file that the build reads.
- `cargo clean -p` also makes Cargo build again, but it needs the profile and the target of the request, and deletes more than the affected compilations.
- Adding the files in the target directory that the compiler read would turn generated files into inputs. In Git, a first collection would then stop because the checkout differs from its commit.

---

<a id="01MAPJPR6FYP7797QTKGQPR4YT"></a>

## End an interrupted collection in order

| Type | Decision |
| --- | --- |
| ID | ADR-INTERRUPTION |
| Status | Accepted |
| Enforcement | behavioral |
| Contributes to | [GOAL-TRUST](product.mara.md#01MAN06650NNJJYQSNCCFY5PRB) |
| Justifies | [REQ-PUBLISH-BASELINE](baseline.mara.md#01MAN0892KPWN3XDEGWBFGMW79) |

On SIGINT or SIGTERM, Ripple stops the tool that it runs, waits for it to end, removes its private directory, and reports the outcome `error`. This covers every tool that a collection starts itself: Cargo, nextest, Git, and the LLVM tools. What it can do about the processes that these start depends on the terminal. Ripple decides once, when the collection starts.

**In the foreground of a terminal**, the tools stay in Ripple's process group. They can write to the terminal, and Cargo, Git, or a build script can ask for a password there. Ctrl-C reaches Ripple, the tools, and their children at once. Ripple recognizes that the terminal sent the signal and does not repeat it at first. Ctrl-Z stops the whole job. If another process signals Ripple alone, Ripple passes the signal to the tool that it started, and to nothing below it.

**Otherwise**, as in CI, under a script without a terminal, or in a background job, each tool leads a process group of its own. Ripple passes the signal to the whole group. So it also reaches a build script, or a test binary that lists its tests.

In both cases, a tool that does not end within 2 seconds gets the signal again. After 2 more seconds, Ripple sends SIGKILL. In a group of its own, the processes that the tool left behind get 2 seconds after its end and then SIGKILL. Ripple waits for the tool only after the last signal, so neither its number nor that of its group can pass to a stranger before.

Nextest gives each running test another process group, which only nextest can signal. It passes the signal on, and kills a test that has not ended after 10 seconds. A second signal makes it kill the tests at once. Ripple therefore gives nextest 12 seconds before it repeats the signal.

An interruption cancels the collection until Ripple has the lock on the baseline. A collection that waits for the lock of another writer does not react to the signal until it gets the lock, and then writes nothing. If that writer never ends, only SIGKILL ends the collection. Once Ripple has checked for a signal under the lock, publication finishes and the collection succeeds. The signals have their usual effect again once the collection has ended.

Some processes can outlive a collection:

- In the foreground, a process below a tool, if it ignores Ctrl-C or if the signal went to Ripple alone. A blocked build script can go on after Cargo has ended.
- Without the foreground, a process below a tool that has left the group of the tool.
- In both cases, the tests of a nextest that is killed or that does not react to the second signal, and the children of a test that ignore the signal. These processes can write into the private directory after Ripple has removed it, which creates it again.
- After SIGKILL to Ripple, its tools and `target/ripple/collect-*`.

The previous baseline stays intact in each case.

The choice has limits:

- It does not follow a job that moves between background and foreground. The tools of a collection that started in the background cannot use the terminal later, and can stop and wait forever if they try.
- If another process signals Ripple's whole foreground group, the tools get the signal from it and from Ripple. Nextest then kills the tests at once.
- Ripple closes the standard input of the tools, so nextest takes no keys. A test runs in its own group and cannot read the terminal.

Rejected alternatives:

- A process group for each tool in every case makes them background jobs of a terminal. The terminal stops a tool that asks for a password, and with `stty tostop` one that only prints. Ripple then waits forever.
- Ripple's own group in every case leaves build scripts running after `kill`, which reaches Ripple alone.
- Passing the foreground of the terminal to each tool would need the job control of a shell.
- A subreaper or a control group could reach every descendant. That is more machinery than the remaining cases justify.
- Without a handler, each interrupted collection would leave its profiles on disk and give a caller no result to read.
