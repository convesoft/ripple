# Background

Ripple succeeds [cargo-affected](https://github.com/max-sixty/cargo-affected) for the projects of convesoft. This page keeps what was learnt while Mara and nx-rust used cargo-affected in December 2026, as the starting material for Ripple's goals, requirements and decisions. Nothing here is decided for Ripple: an item on another page decides.

## Where it comes from

- The record below is the issue `mara-bavqj1` of [convesoft/mara](https://github.com/convesoft/mara), as of 2026-12-24. It speaks from Mara's side: "candidates" are changes Mara wanted in cargo-affected, and "a new project" is Ripple.
- Mara pins cargo-affected at upstream commit c21ef98769aa5b4d3b2d420293422c8a1e35c2b3, which reports version 0.4.1 and is licensed `MIT OR Apache-2.0`.
- Mara's use of it: `docs/distribution.mara.md` ("Select tests locally" and "Continuous integration"), `ADR-NX-RUST-TASKS` in `docs/decisions.mara.md`, the two rules under `[[workspace.metadata.affected.rule]]` in `Cargo.toml`, `scripts/refresh-coverage-baseline.sh` and `scripts/copy-coverage-baseline.sh`.
- nx-rust's side: `nx-rust/docs/ci.mara.md` and `nx-rust/docs/decisions.mara.md` of [convesoft/nx-rust](https://github.com/convesoft/nx-rust), and its issues nxr-fx8mkg, nxr-9bhdmb, nxr-za2amk, nxr-hsds6e, nxr-e3ae3s, nxr-4byqv8 and nxr-4bhgkd.

## What the maintainer has settled

- The project is new, named Ripple, and not a fork kept in step with upstream. It may start from cargo-affected's code, which its license allows.
- The crate is `cargo-ripple`, published as the placeholder 0.0.0, so the command is `cargo ripple`.
- It ships a binary for Node as well, so that nx-rust uses it without the workarounds listed below.
- It takes the candidates below into account from the start.

## The record from Mara

Goal: the maintainer decides, for each change to cargo-affected that Mara's coverage collection would gain from, whether to propose it upstream, carry it in a fork, build it in a new project, or drop it.

Context: Mara pins cargo-affected at upstream commit c21ef98 (max-sixty/cargo-affected, 2026-12-20), in `.github/workflows/coverage.yml` and in the maintainer's mise configuration, because no release since 0.4.1 holds the coverage of started executables (#183) or rules that select single tests (#41). The measurements are in mara-jc2nb8, taken on 2026-12-24 on a machine with 32 threads and 14 GB of memory. Every collection ran under Berth's `memory_high` of 7,316 MB, and what exceeds that limit goes to swap, so the swap peaks below show how far a run went past 7.1 GB, not what a machine without the limit would swap. This issue collects what they suggest changing in cargo-affected, so that an upstream issue or a fork can start from one page. Source references are to that commit.

Recommendation: propose candidates 1 to 4 upstream. Each is small and helps every user of the tool, and nx-rust's own option is expected to cover candidate 1 for Mara in the meantime. Start a fork only if upstream declines candidate 1 and nx-rust's option proves not enough. Drop candidate 5.

Candidates, most valuable first:

1. Instrument workspace crates only. `collect` adds `-C instrument-coverage` to `RUSTFLAGS` (`coverage_rustflags`, `src/collect.rs:1669-1686`), so every dependency is instrumented, although no change in the repository can touch a registry dependency and `Cargo.lock` is part of the baseline's fingerprint.
   - Measured with a `RUSTC_WRAPPER` script that removes the flag for crates whose manifest is outside the workspace. At 8 test threads: test time 168 s against 324 to 326 s, CPU 17 min against 60, a swap peak of 10 MB against 1.0 to 3.7 GB. At 32 test threads: 63 s and at most 281 MB of raw profiles, where the full instrumentation was stopped by systemd-oomd after 128 s with 24.8 GB of swap and 6.5 GB of raw profiles.
   - Selection was the same, name by name, for four one-line edits (40, 623, 35 and 49 tests).
   - Upstream form: pass the flag through `RUSTC_WORKSPACE_WRAPPER`, which Cargo runs for workspace members only, behind a setting, because a repository with `path` dependencies outside its workspace needs them instrumented.
   - nx-rust is adding the same as `skipDependencyCoverage` (nxr-9bhdmb), which skips registry and git dependencies and keeps those that depend on a local crate. It is not measured on Mara yet; mara-jc2nb8 measures it after the nx-rust release, and a proposal should cite that result. If upstream gains a setting, the option becomes a pass-through.
2. Make staged profiles readable before merging. `daemon::modes_hold_whatever_the_umask_and_a_lock_of_another_mode_is_refused` starts `mara` under `umask 0777`, so the child writes its profile with mode 000, and `llvm-profdata merge` of Rust 1.100.0 aborts on it ("PLEASE submit a bug report", exit 132). After `chmod 644` the same file merges. The merge is in the runner shim (`src/shim.rs:252`); a few lines before it would give that test its coverage. The abort itself is a bug in LLVM's tool that could be reported there.
3. Keep generated code of the build directory out of the database. `llvm-cov export` gets `--ignore-filename-regex=/rustc/|/\.cargo/|/target/` (`src/collect.rs:668`), but a comment at `:660` says that the regex shrinks `files[]` only and leaves `functions[]` intact. The filter that decides is `DbKeys::key` (`src/coverage.rs:244-274`), which gives a key to any path under the repository root and rejects only files outside it. `target/affected/build/...` is under the root, so files such as `target/affected/build/debug/build/cranelift-codegen/<hash>/out/isle_x64.rs` are stored: 117,936 of 600,889 ranges, all from cranelift's build scripts. Candidate 1 removes those of dependencies as a side effect; a workspace crate's own generated code would still be stored.
4. A release, and a way to tell builds apart. The pinned commit and 0.4.1 both report version 0.4.1, and a version manager's shim hides a changed build, so after a change of the pin a baseline needs `--fullCollect`. A release with #183 and #41 lets Mara pin a version again.
5. Coverage of forcibly terminated subprocesses. A contributor proposed it as #181 and upstream closed it as not planned on 2026-12-08, "for now to keep the surface area small". The proposal is an opt-in mode using LLVM's continuous profiles (`-C llvm-args=-runtime-counter-relocation` and `%c` in `LLVM_PROFILE_FILE`); the project's bot confirmed on 2026-12-01, on x86_64 Linux with rustc 1.100.1, that the profile left after `SIGKILL` is usable. A fork could carry it. Mara's need is small: the tests that kill or interrupt `mara` on purpose have no coverage, are reported as new and run on every selection, and since PR #262 the test helper ends daemons with SIGTERM.

Not a candidate: rules, which work as Mara needs since #41.


Added on 2026-12-24 after nx-rust 1.0.0-rc.5 was turned on (mara-fy3pm1, mara-m69fdh):

6. Merge the profiles that can be read when one of a test's profiles is corrupt. A test that stops `mara` on purpose leaves a truncated profile of that process, `llvm-profdata merge` fails with "invalid instrumentation profile data" and "no profile can be merged", and the runner shim then skips the whole test: five tests have no coverage for that reason, with the umask case of candidate 2 the sixth. `llvm-profdata merge` has `--failure-mode=all`, which fails only when every input is bad. With it those tests would keep the coverage of the test process and of the processes that ended normally.
   - The cost today is more than six tests that run on every selection. `cargo affected collect --diff` after a commit that changes no Rust code re-runs only those six, gets no ranges and stops with "coverage extraction yielded no ranges for any of the 6 completed tests ... refusing to overwrite stored coverage". nx-rust then drops its record of the baseline's context, and every affected run falls back to full suites until a full collection. So Mara refreshes its baseline with a full collection only.
   - A second change would help on its own: `collect --diff` with nothing new to store could succeed when the stored coverage is intact.

Candidate 5 is worth more than the recommendation above gives it. With `executableCoverage`, eight tests that end `mara` by a signal keep partial coverage, so an edit to the code they check would not select them. A rule in `Cargo.toml` selects them by name (mara-fy3pm1), and a new test of that kind has to be named to match. Coverage of forcibly terminated processes would make that rule unnecessary.

Checked on 2026-12-24, for the decision:

- License: `MIT OR Apache-2.0`, in `Cargo.toml` and in one `LICENSE` file that holds both texts, copyright 2026 Maximilian Roos. Both allow a fork to be changed and published. A fork keeps the copyright notice and the license text, and under Apache-2.0 marks the files it changes. The repository has no `NOTICE` file, contributor agreement or trademark statement.
- crates.io has no scopes, and upstream owns the name `cargo-affected`. A fork needs a crate name of its own, such as `convesoft-cargo-affected`; its binary can keep the name `cargo-affected`, so `cargo affected` and nx-rust work unchanged.
- Upstream has one open issue, a monthly tracking issue of its bot, and one open pull request, #172 of an outside contributor, open since 2026-11-25 and about something else. Its last release is 0.4.1 of 2026-09-23; its last push was on 2026-12-20. Replies to issues are written by an agent on the owner's behalf.
- None of the candidates 1 to 4 and 6 has an issue or pull request upstream, open or closed. Candidate 5 was refused once, in issue #181. Pull request #173, which first carried continuous profiles, was closed as superseded: two of its three parts landed through #183 and #182, and the third went to #181.

Candidates from nx-rust's tracker (`convesoft/nx-rust`, `.zban/`). None has an issue upstream, except as candidate 7 says:

7. A Cargo workspace below the top of its git repository. 0.4.1 missed changes there, which an outside contributor reported in upstream's #167 and the unreleased #170 fixed by storing paths relative to the git root. What remains: a baseline can hold rows of both kinds, so that `collect --diff` leaves tests with old rows never selected (nxr-4bhgkd, nxr-hsds6e). #170 says that such a database selects too few tests until its next full collection, so upstream knows and accepts it. nx-rust sets `diff.relative`, reads the baseline to learn its path base and collects in full when the two mix.
8. Exit statuses that tell errors apart. Every error of cargo-affected's own exits with 1, so only the message names the refusal "refusing to overwrite stored coverage", after which the stored data is intact (nxr-e3ae3s). nx-rust plans to compare the database before and after; that issue is in progress and nothing is merged.
9. A `status` that does not write. It writes to the database through a `-wal` file while it runs, so a task that Nx hashes meanwhile sees a change and runs its full suite (nxr-4byqv8, cancelled as safe). nx-rust has no workaround for it: its guard runs the full suite, and the selection of such tasks is lost.
10. A report of what the build supports. Whether a build follows the executables that tests start cannot be asked of it, and every commit since the release reports 0.4.1, so nx-rust infers it from the baseline's rows (nxr-fx8mkg). This goes with candidate 4.

Also from nxr-hsds6e, a change of behaviour and not a defect: for a change to a function that no test reaches, builds after 0.4.1 select fewer tests than 0.4.1, by upstream's design. A fork inherits it.

A fork would let nx-rust drop its workarounds for candidates 7 and 10, and spare it the one planned for candidate 8, as well as add the six above. Distinct exit statuses and a report of capabilities replace code in the plugin that guesses.

### The maintainer's direction on 2026-12-24: probably a new project

Not decided yet. The maintainer leans to a new project of their own in place of a fork, which takes the candidates above into account from the start and ships a binary for Node, so that nx-rust uses it without the workarounds. The earlier recommendation, upstream issues first, predates this.

Two further candidates, taken from tools for other languages. Neither exists in cargo-affected, and neither was measured for Mara:

11. Record the files that each test opens, and select a test when one of them changes. Go's test cache records the files and environment variables a test reads, and testtrim traces system calls for the same purpose. It would catch a changed fixture, and any other file a test reads directly, without a rule, which is its gain in safety. It would not replace Mara's rule for the host tests by itself: those tests open built outputs that git ignores, the Node addon, `mara.wasm`, `souffle.wasm` and the Soufflé binary, so a trace never names the Rust sources or the build scripts behind them. That rule goes only if the tool also maps a built output to its inputs, or traces the build. Open: that mapping, how to trace on each platform, and what tracing costs a collection.
12. Store a hash of each function in place of line ranges, as pytest-testmon does. A baseline would age more slowly, since code that moves, or an insertion above it, would not shift the ranges of unchanged functions. A change that only reformats a function or edits a comment in it selects nothing only if the hash is of a normalised form, the tokens or the syntax tree without comments and whitespace; pytest-testmon hashes the syntax tree without positions. A hash of the text changes with every such edit.

Notes for the design, from the discussion; the statements about other tools are from descriptions and general knowledge, not from running them:

- Keep nextest as a requirement. Coverage counters belong to a process, so the coverage of one test needs that test alone in its process, which nextest gives and the standard runner does not. Without nextest the tool would have to start the test binary once per test and schedule and report itself, or ask for changes to the test code. nextest also gives a stable list of tests as JSON and the filter expressions that carry a selection and the rules. It runs no doctests; nx-rust runs those in full beside it.
- nextest has no plugin interface. A tool builds on its target runner, of which one is active at a time and which cargo-affected's shim uses, on wrapper scripts, which can be applied by filter, on setup scripts and on its JSON output. Wrapper and setup scripts are both experimental, so their user has to opt in. A wrapper script of the user turns the target runner off for the tests it matches unless its `target-runner` option says otherwise, so a shim in the target runner can be bypassed without notice. `cargo nextest affected` is therefore not possible. No naming or trademark policy of the nextest project was found for a crate name such as `nextest-affected`; the crates with that prefix are the project's own, so ask its maintainers first.
- nx-rust's workarounds go when the tool reports more, whatever calls it: what the build supports, a result that tells a refusal with intact data from a failure, the path base of a baseline, and a `status` that does not write (candidates 7 to 10). A binary for Node gives nx-rust that directly and costs a build per platform, as `mara-node` has; a command with versioned JSON output gives the same to other callers.
- Static analysis is no replacement for coverage here. It needs no instrumented build, but it stops at a started process: most of Mara's tests start `mara`, so any change to it would select them all, the 691 to 701 tests that ran before coverage followed executables. With coverage, two narrow edits selected 55 and 67 tests, and one that most tests reach about 570. It also cannot see inputs that are not code, and precise versions need the compiler's internals on a nightly toolchain. It may serve tests without coverage, such as new ones.
- Other tools found: cargo-difftests (LLVM coverage per test, with a client library in the tests), testtrim (coverage and git changes, for Rust by file), cargo-impact (builds on cargo-difftests and can emit a nextest filter), testless (static, by function), rustyRTS (a research proposal on the compiler's MIR). None was run, and none advertises following the executables that tests start.
- Starting from cargo-affected's code is allowed by its license, also for a project with another name and design: instrumenting the build, attributing profiles through a runner shim, mapping changes to functions and keeping a database in step with commits are the hard parts either way.

A further candidate for a new project, from the maintainer on 2026-12-24:

13. Select by file: run the tests that execute the files given as arguments, as if those files had changed, in place of reading the change from git. It would give Rust a `test:files` command (`set-up-project-commands`), which nextest cannot, since nextest selects by test name and filter and not by file. The database already holds the mapping, because a test executes its own function. Checked in Mara's baseline at 38fa1d6: `crates/mara/tests/programs/interrupt.rs` declares two tests, and exactly those two, `interrupt::` in `mara::programs`, have rows for that file. Given a source file it answers which tests run it: 404 tests have rows for `crates/mara/src/cli/read.rs`, more than the 67 that a one-line edit there selects, since it selects for the whole file.
    - It needs a baseline. A test file written since the last collection has no rows; the fallback is to map the file to its module path through the crate's module tree and to emit a nextest filter on that prefix.
    - It returns the tests that touch a file, which for a file of shared test helpers is more than the tests declared in it.

---

<a id="01MAP10F11CWP1BBWFG9S1DM5B"></a>

## A handled change can keep forcing whole-crate runs

| Type | Risk |
| --- | --- |
| ID | RISK-REPEATED-CHANGES |
| Status | Accepted |
| Kind | Operational |
| Threatens | [GOAL-FOCUSED-TESTS](product.mara.md#01MAN0664NQS8MCDD26R0PZBJ7) |
| Threatens | [GOAL-INTEGRATION](product.mara.md#01MAN066597S07J0H47SE1TGH7) |

Mara reported this on 2026-12-25 with cargo-affected at `c21ef98` and nx-rust `1.0.0-rc.7`. A [diff collection](https://github.com/max-sixty/cargo-affected/blob/c21ef98769aa5b4d3b2d420293422c8a1e35c2b3/src/db.rs#L476-L495) updates only tests with new coverage. [Selection](https://github.com/max-sixty/cargo-affected/blob/c21ef98769aa5b4d3b2d420293422c8a1e35c2b3/src/selection.rs#L420-L484) combines paths changed since each retained revision. If coverage cannot explain a path, nx-rust can widen the run to the entire crate.

As recorded in `mara-848c1a`, a refresh from `38fa1d6` to `5a8f61d` reran 764 tests. Mara reported 758 stored results in 4 min 4 s. Both revisions remained. The diff still included a comment added to `Cargo.toml`. The next affected run selected the entire crate. On [Mara PR 279](https://github.com/convesoft/mara/pull/279), the older baseline led to 717 tests and 644 s on x64.

In [nx-rust PR 171](https://github.com/convesoft/nx-rust/pull/171), the plugin chose a full collection after identifying `Cargo.toml`, `programs.test.ts`, and `interrupted.rs`. The reported run stored 1,070 tests at one revision in 3 min 9 s. See `nxr-nnsh7d`.

An [empty plan already succeeds](https://github.com/max-sixty/cargo-affected/blob/c21ef98769aa5b4d3b2d420293422c8a1e35c2b3/src/collect.rs#L245-L261). In `mara-5h6379`, six tests with known gaps ran and produced no usable mappings. The collector exited with status 1. Mara had to recognize both the refusal and the plugin's `stored nothing` message to keep using the baseline.

---

<a id="01MAP10F2WXG4H8WCEKT6PSHJD"></a>

## A named nextest profile can replace a selection

| Type | Risk |
| --- | --- |
| ID | RISK-PROFILE-OVERRIDE |
| Status | Accepted |
| Kind | Operational |
| Threatens | [GOAL-FOCUSED-TESTS](product.mara.md#01MAN0664NQS8MCDD26R0PZBJ7) |
| Threatens | [GOAL-TRUST](product.mara.md#01MAN06650NNJJYQSNCCFY5PRB) |

The [pinned collector](https://github.com/max-sixty/cargo-affected/blob/c21ef98769aa5b4d3b2d420293422c8a1e35c2b3/src/collect.rs#L1043-L1070) writes its selection to `profile.default.default-filter`. Mara's `ci-affected` profile sets its own default filter to exclude `mara::performance`. That filter replaced the selection.

On [Mara PR 285](https://github.com/convesoft/mara/pull/285), the collector planned [708 tests](https://github.com/convesoft/mara/actions/runs/51685692347) and then [6 tests](https://github.com/convesoft/mara/actions/runs/51687622743). Nextest ran 1,016 each time. The collector exported function maps only for selected binaries. The second run reported missing maps and stored coverage for 264 tests.

The nx-rust team later reproduced the override with cargo-affected 0.4.1 and `c21ef98`. In `nxr-t5cdax`, a fixture ran nine tests instead of four before the fix in nx-rust commit `128f888`. Filtering by name can still include a namesake in another binary. Nextest takes the union of repeated `-E` expressions. Adding another expression can widen a run.

A separate check with nextest 0.9.152 used two binaries with a test named `read`. The first binary also had a `rename` test. A named profile excluded a third, performance-only binary. The profile override and two separate `-E` expressions each ran three cases. One expression, `binary_id(=fixture::first) & test(=read)`, ran only the intended case and preserved the profile exclusion.

---

<a id="01MAP1A75X95VC9BVN3ZTNFYKK"></a>

## A filter can hide a live test and a baseline can name a deleted one

| Type | Risk |
| --- | --- |
| ID | RISK-STALE-INVENTORY |
| Status | Accepted |
| Kind | Operational |
| Threatens | [GOAL-TRUST](product.mara.md#01MAN06650NNJJYQSNCCFY5PRB) |
| Threatens | [GOAL-INTEGRATION](product.mara.md#01MAN066597S07J0H47SE1TGH7) |

In `nxr-t5cdax`, nx-rust kept the named profile's default filter. Under that profile, it passed planned test names to `collect --diff` with `-E`. With multiple `-E` options, nextest runs cases that match the profile and any one expression. To narrow a selection with an exclusion, combine them in the same expression. At the time of the report, the fix in `128f888` was unreleased. Its pull request depended on [nx-rust PR 171](https://github.com/convesoft/nx-rust/pull/171).

The workaround used names alone because cargo-affected at `c21ef98` also applies the filter to discovery. A binary filter hid cases from the inventory used to [remove missing tests](https://github.com/max-sixty/cargo-affected/blob/c21ef98769aa5b4d3b2d420293422c8a1e35c2b3/src/db.rs#L504-L522). The collector deleted coverage for eight of ten tests in the nx-rust fixture.

The opposite failure appears in `nxr-3ws27v`. After the fixture removed `tests/data.rs`, cargo-affected 0.4.1 still selected tests in `app::data`. Nextest rejected the stale binary ID with status 94. Every grouped task failed, including those for other crates. The same stale ID also blocked incremental collection.

In a local check with nextest 0.9.152, a filtered binary appeared as `skipped` with an empty case list. Renaming its file removed the old binary ID from the full inventory. Using that ID alongside a valid one failed with `operator didn't match any binary IDs`. Using the current IDs ran both intended cases.

A wider listing cannot confirm a removal either, because package versions, `test = false`, and feature unification can each hide a live test from it.
