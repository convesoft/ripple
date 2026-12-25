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

Ripple leaves out the target directory of the request as [REQ-WORKSPACE-CHANGES](selection.mara.md#01MAN06ZBG5DTM75EK74RT8V5W) describes. The directory can lack a cache mark, for example if only the baseline was restored into it. It can also hold sources, since `--target-dir` accepts any directory. So a collection keeps the inputs there that the previous baseline lists. Ignore rules and cache marks still apply to them. In Git, such a file that is untracked makes the checkout differ from its commit.

Ripple cannot tell any other untracked file there from a build output, even if the compiler reads it. A build script can write a file there that the crate includes. Two limits follow:

- Without Git, a source file inside the target directory is an input only if an earlier baseline lists it. A first collection with the target directory pointed at a directory of sources misses them. Keep sources out of the target directory or track them in Git.
- If a link inside the target directory is retargeted, the change goes unnoticed.

A collection treats the directory of `--build-dir` in the same way, as [ADR-BUILD-DIRECTORY](#01MAQ815HKTCQE1X0KZYVHZ62N) describes.

Ripple marks the directory as a cache if it creates it, as Cargo does. A later request with another target directory then leaves it out too.

- Reading the context before Cargo resolves the dependencies stores a missing lockfile. The next `status` then reports `incompatible`.
- Leaving the lockfile out of the comparison would hide a change to a dependency.
- Leaving out what a link leads to, or each link that leads to the baseline, can hide an edit to a file that the build reads.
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
- After SIGKILL to Ripple, its tools and `target/ripple/collect-*`, or `ripple/collect-*` in the directory of `--build-dir`.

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

---

<a id="01MAQ815HJJ2JP15B1WJPGJCJ0"></a>

## Let the caller choose the directory of the instrumented build

| Type | Requirement |
| --- | --- |
| ID | REQ-BUILD-DIRECTORY |
| Status | Draft |
| Contributes to | [GOAL-INTEGRATION](product.mara.md#01MAN066597S07J0H47SE1TGH7) |

With `--build-dir <path>`, `collect --full` and `collect --diff` put the instrumented programs where `cargo build --target-dir <path>` would put ordinary ones. For example, `app` lies at `<path>/debug/app`, and a test that looks for `../tool-1.0/tool` from the directory of that program finds `<path>/tool-1.0/tool`. The caller can put such files there before the collection.

A relative path starts from the current directory. Ripple creates a missing directory and leaves the files of the caller as they are. Only a file with the name of a build output is replaced, as Cargo does.

A collection never gives a wrong baseline because another checkout or an ordinary build used the directory before. If the directory cannot be used safely, Ripple refuses before it writes to the directory and says how to go on.

---

<a id="01MAQ815HKTCQE1X0KZYVHZ62N"></a>

## Give Cargo the chosen directory and keep the intermediate files apart

| Type | Decision |
| --- | --- |
| ID | ADR-BUILD-DIRECTORY |
| Status | Draft |
| Enforcement | behavioral |
| Contributes to | [GOAL-TRUST](product.mara.md#01MAN06650NNJJYQSNCCFY5PRB) |
| Justifies | [REQ-BUILD-DIRECTORY](#01MAQ815HJJ2JP15B1WJPGJCJ0) |
| Justifies | [REQ-INSTRUMENTATION](#01MAN07Q5DCXD142M4D2924AP8) |

The directory of `--build-dir` is the target directory that Ripple gives to Cargo.

| Path | Content |
| --- | --- |
| `<path>/<profile>/` | The programs, examples and libraries of the build. `<profile>` is `debug` by default and `release` with `--release`. |
| `<path>/<triple>/<profile>/` | The same, if the request names a `--target`. |
| `<path>/ripple/` | Private files of Ripple. Among them are the intermediate files of Cargo and the test binaries. |

A test that looks for a file beside its own test binary, and not beside a program, does not find the files of the caller. The same holds in an ordinary build that sets `build.build-dir`. Without the option, the build stays in `target/ripple/build-<hash>`.

The hash covers the choices of the compiler wrapper: the workspace root, the directories of external packages, which of these packages get coverage, and the wrapper of the user. Cargo sees none of them. It also gives a package of two checkouts the same name and compares only the times of the files, so it would reuse the crates of one checkout for the other. In the chosen directory, the hash names the directory of the intermediate files, `ripple/build-<hash>`. Each checkout and each plan therefore compiles its own crates. Cargo then puts the final artifacts into place again, even if nothing had to be compiled. Crates that an ordinary build left in the directory are never reused.

One collection at a time can use a chosen directory. It holds a lock on `ripple/lock`, and a second one is refused. Otherwise one checkout could replace the programs while the tests of the other run. This refusal comes once Cargo has resolved the dependencies, so a missing `Cargo.lock` can exist afterwards. Every other one comes before anything is written.

These directories are refused with the cause `unusable-build-dir`:

- A path that is or goes through something other than a directory, or that is not UTF-8.
- The target directory or the build directory of ordinary builds, or a directory that holds one of them. An instrumented program would replace an ordinary one.
- A directory that holds the workspace or a package of it.
- A directory that holds the baseline or a file that belongs to it, or that would take the place of one.

Ripple follows symbolic links before it compares the paths. It does not check the links inside the directory, since a caller can link a tool there. It does not recognize the directory of an ordinary build of another workspace, or `target/<triple>` of this one. The result of the collection is correct there too, but the instrumented programs replace the ordinary ones until the next ordinary build.

The directory is no input of the context. The commands `select` and `run` always use the ordinary target directory, so no baseline would ever fit if the directory counted. The place also changes neither what is compiled nor which functions a test runs. What can change a test is the content of the files that the caller puts there. These are the same undeclared files as those in an ordinary target directory. Name them under `runtime`, as [ADR-DECLARED-INPUTS](interface.mara.md#01MAPDTTQA4CX2DQXBVNKK5CDN) describes, so that a new version makes the baseline incompatible.

During the collection, untracked files in the directory are no inputs and do not make a checkout differ from its commit. `status`, `select` and `run` do not know the directory. If it lies in the workspace but outside the target directory, only an ignore rule or a cache mark leaves its files out there. Without either, they count as added, which selects more tests and never fewer. Ripple marks the directory as a cache if it creates it. If the caller creates it, the caller adds an ignore rule. A directory outside the workspace, or below the target directory, needs neither.

Rejected alternatives:

- Reporting the directory in use would come too late, because the same command builds and runs the tests.
- A fixed directory would still need a rule for two checkouts that share a target directory.
- One directory for the final and the intermediate files would let Cargo reuse crates of another checkout or of an ordinary build. Ripple would have to refuse the directory after every change of the plan.
- An environment variable or a configuration key would be a second way to say the same.
