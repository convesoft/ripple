---
title: Prototype a comparison of compiled code to find what a change affects
status: in-progress
type: task
parent: rpl-n4trbd
blocked_by:
  - rpl-v918n6
related:
  - rpl-3vse6e
created_at: 2026-12-29T16:22:14Z
---

Find out whether static analysis can narrow a change with the effect `packages`, before anything is built into Ripple.

## The idea

Static analysis answers what changed. Coverage keeps answering which tests ran it.

The [background](../docs/background.mara.md) rejects static analysis as a replacement for coverage, because it stops at a started process and most of Mara's tests start `mara`. That still holds. Here it has another job. If the source comparison says `packages`, compare the compiled functions before and after the edit, with the constants, vtables and other data that they refer to. Then select the tests whose coverage names a function that differs.

- A new function that nothing calls selects nothing. If something calls it, the caller differs.
- A changed constant shows in the functions that use it.
- It may also narrow included text files (rpl-3vse6e) and code that a build script or a macro generates.

## Prototype

Throwaway code outside `crates/`. Use about 10 steps of the playground that the epic describes, spread over the range, with step 2 and step 90 among them.

- [x] For each step, record what Ripple selects now and what the comparison would select.
- [x] Decide which build to compare. The instrumented build matches the coverage but must then be compiled for each selection. The ordinary build must be kept or hashed at collection, and compiled for it first if it is missing: `collect --full` in a clean checkout leaves no `target/debug`. Report the time and disk use of the choice.
- [x] Compare two builds of the same source first. They must show no difference. Look at symbol names, crate hashes, codegen units and absolute paths.
- [x] Handle line numbers in panic messages and in `line!()`, which change with every shift. Do not hide a line that a test can observe.
- [x] Look for tests that it would leave out wrongly. Run the edits of `reference_selection`, and new ones that add a function, change a constant, a `static`, an import, a type's layout and a trait implementation, and remove an implementation. Confirm each with a full run that shows which tests fail.
- [x] Compare with cargo-affected, to learn whether Ripple can become clearly better than it. The maintainer added this on 2026-12-29. The section below says how.
- [x] List what the comparison cannot see, such as a file that a test reads when it runs, or code that runs only during compilation. These keep the present effect.

## Decide

- [x] Report a table of the steps with the counts, the cost and every omission of all three selections, and recommend to build it or not. Say plainly where Ripple is better than cargo-affected, where it is worse, and what the static analysis would change. Stop if the selection does not clearly shrink or an omission cannot be ruled out.
- [x] If it is worth building, propose a decision for [selection.mara.md](../docs/selection.mara.md) and correct the sentence on static analysis in the background to name this use. Ask the maintainer before accepting it.

See [ADR-CHANGE-EFFECTS, REQ-UNCERTAIN-CHANGES, RISK-INDIRECT-INPUTS](../docs/selection.mara.md) and [GOAL-TRUST](../docs/product.mara.md).

## Compare with cargo-affected

Record for each measured step, for cargo-affected and for Ripple as it is now:

- how many tests it selects
- how long the selected tests run, and separately how long the selection and the collection of its data take
- which tests that fail in a full run it leaves out

Most steps pass all their tests, so the last point shows nothing there. Use the edits of the prototype that break code on purpose too.

For the prototype's own selection, record the number of tests and the omissions, and the run time if that list of tests can be run.

- Give each tool its own worktree of the playground, the same test filter and the same starting commit.
- Run the timings one after the other, with nothing heavy beside them.
- If the playground lacks something that cargo-affected needs, set it up only in that worktree and note it here. Do not change the playground branch.
- Keep the results of steps that are already measured and add only the missing columns.

### Decision of 2026-12-29: cargo-affected is a reference, not a condition

The maintainer corrected this comparison. The prototype is decided by comparing it with Ripple as it is now. In the maintainer's words:

> It is a reference, not a condition: decide on the prototype by comparing it with Ripple as it is now.
>
> Compare which tests are selected, not only how many. For each step, store the list of tests from each tool and from the prototype, and report:
> - tests that only Ripple selects, grouped by Ripple's reason, and how many of them the prototype would drop
> - tests that only cargo-affected selects, each group explained: a possible miss in Ripple, or a needless selection by cargo-affected
> - for a sample of the tests that the prototype drops, whether the change can really affect them
>
> A smaller selection counts as better only if the dropped tests are not affected. File a possible miss in Ripple as its own issue. Keep this to the steps you measure anyway. If cargo-affected takes much work to run on a step, skip it there and say so.

## Results of 2026-12-29

Scripts, raw data, the list of tests per step and tool (`lists/`), the sample (`data/sample.txt`) and all JUnit files: `~/Work/local/experiments/2026-12-29-ripple-compiled-code`. `table.py`, `lists.py`, `suspects.py` and `sample.py` print the tables again. Measured with Ripple 362230d, cargo-affected 0.4.1 (c21ef98) and Rust 1.100.0 on Linux x86-64. Ripple's misses were checked again with `main` at 61b69e4.

### Recommendation, corrected after the review of pull request 74

**Do not build the narrowing.** The first version of this section recommended it. An independent review then found failing tests that the prototype drops and `main` selects. The rule under "Decide" says to stop if an omission cannot be ruled out. The maintainer decides.

Failing tests that `main` selects and the prototype leaves out, each reproduced in a small workspace with a full nextest run:

| Change | Why the comparison misses it |
| --- | --- |
| `static INDEX: (&str, u32, u32) = ("lib.rs", 7, 11)`, the 7 becomes 8 | It has the layout of a panic position, which the tool ignores |
| A constant, with `incremental = false` for its package, or `CARGO_INCREMENTAL=0` before and after or only after the edit | Objects are missing or old, and the tool reports no difference |
| A constant in a source file that a test reads when it runs | Compiled code shows no use of it |
| A constant in a module that `build.rs` imports, whose value a test reads from `OUT_DIR` | The cause `compile-time` is dropped, because the file is not named `build.rs` |
| A blank line above `pub const OBS: fn() -> u32 = || 4u32.observe();` with a `#[track_caller]` method | A method on a primitive type counts as one of the standard library |
| One of three `#[no_mangle] static VERSION` with the values 1, 1, 2 in independent crates | The set of hashes stays the same |
| A `static` with `link_section = ".group_metadata"` | The tool skips sections that start with `.group` |

Some of these are faults of throwaway code. A real one could fix them, but needs a fallback for each case that it cannot explain, and each fallback costs part of the gain:

| Policy, at the 8 steps | Tests | Fewer than Ripple |
| --- | --- | --- |
| Ripple today | 6,354 | |
| As the prototype measured it | 3,747 | 41.0% |
| Replacing only the three causes that the proposed decision names | 4,535 | 28.6% |
| Also keeping whole steps with symbols that nothing refers to (the review's estimate) | 5,016 | 21.1% |

With the second policy, steps 82 and 90 gain nothing. Of the four timed steps, only step 42 then gets faster, by about 7 s, against 1.5 to 2 s more for each selection and 10 to 17 s more for a collection.

What stays true: the prototype adds the tests of all five open misses, and it selected all 22 failing tests of nine newer edits of the corpus. A comparison that only adds tests would be safe, but keeps the dependence on rustc internals and the cost, and makes no selection smaller. Each open miss has its own issue.

**To revisit this**, start with the experiment folder and the table above. The first questions are whether rustc offers a stable way to compare functions, and whether the wait for the tests, not their number, has become the problem.

### What was compared

Each compiled function is hashed with the functions and data that it refers to, before and after the change. A function that differs selects the tests whose coverage names it. If code or data without coverage differs, such as a derive, a vtable, a `static` or drop code, the functions that refer to it count. Ripple's own reasons stay, except `uncertain-change` for causes that compiled code shows.

### Steps

All tests passed at every step, so the steps show no omissions.

| Step | Tests | cargo-affected | Ripple today | Prototype | Dropped from Ripple |
| --- | --- | --- | --- | --- | --- |
| 2 | 764 | 184 | 764 | 476 | 288 |
| 16 | 807 | 446 | 585 | 459 | 126 |
| 22 | 820 | 129 | 591 | 141 | 450 |
| 33 | 797 | 527 | 797 | 604 | 193 |
| 42 | 835 | 205 | 835 | 316 | 519 |
| 52 | 924 | 401 | 924 | 924 | 0 |
| 62 | 992 | 637 | 992 | 992 | 0 |
| 72 | 997 | 735 | 997 | 754 | 243 |
| 82 | 1,003 | 683 | 1,003 | 676 | 327 |
| 90 | 1,015 | 395 | 782 | 321 | 461 |

Steps 12 and 32 were replaced by 16 and 33, because they change `Cargo.lock` and both tools would run everything. At steps 52 and 62 Ripple runs everything because of files that are no Rust code (`queries/lean/tags.scm`, `scripts/build-lean-grammar.sh`, `.mara/rules/changes.dl`). The prototype adds no test to Ripple's selection at any step.

### Which tests differ

**Only Ripple, not cargo-affected**: 3,928 tests over the ten steps.

| Ripple's reason | Tests | The prototype drops |
| --- | --- | --- |
| Added function and change outside functions | 1,354 | 899 |
| Added function | 924 | 905 |
| Full suite (steps 52 and 62) | 878 | 0 |
| Added function, change outside functions, name resolution | 705 | 704 |
| Path rule, besides the above | 61 | 0 |
| Incomplete coverage, besides the above | 6 | 0 |

**Only cargo-affected, not Ripple**: none at any step. So there is no possible miss in Ripple to file.

**cargo-affected, but not the prototype**: 99 tests, all needless.

- 92 are selected because something outside a function changed in a file that the test ran ("structural backstop"). The tests ran other, unchanged functions of that file.
- 1 is selected because the root file of its test crate changed. The change adds a test there and edits another one.
- 6 have the kind `new`, because cargo-affected could not read their coverage. Ripple has complete coverage of them, and it names nothing that the step changes.

**Sample of dropped tests**: 40 tests over the 8 steps. For each step: the 2 that ran the most functions whose source names something changed, including the type around a changed field, the 2 that ran the most functions of changed files, and 2 at random for each combination of Ripple's reasons. The ranking uses source and coverage, no compiled code.

- None can be affected. The names that made tests look suspicious belong to other things: `Check::Kept` is not the changed struct `Kept`, `CROCKFORD` is a separate constant in each function, and `CONFIG_PATH` was only used in a new place.
- At steps 2 and 16 no dropped test ran any function of a changed file. Over all steps 169 did. The functions they ran there are unchanged, for example `Hash::of_bytes` beside the changed `Hash::from_hex`.

### Edits that break code on purpose

| | Edits | Failing tests | Selected: cargo-affected / Ripple / prototype | Left out: cargo-affected / Ripple / prototype |
| --- | --- | --- | --- | --- |
| Mara, step 90 | 18 | 542 | 5,605 / 14,024 / 6,028 | 85 / 0 / 0 |
| Fixtures (corpus and 26 tests of a new workspace) | 51 | 86 | 642 / 575 / 213 | 18 / 15 / 2 |

They cover an added function, method lookup, constants, a `static`, imports, the layout of a type, trait implementations added and removed, embedded text and line shifts. Nothing failed without an edit.

**Left out by the prototype:**

- `app::all program_names_its_line`: a test that reads the line of a panic from the output of a program. ADR-ITEM-HASHES accepts this limit for standard functions such as `unwrap`. Counting these lines finds the test, but one added comment line in Mara then selects 397 tests instead of 14.
- `prepared order`: the order of setup scripts, which is configuration. Fixed on `main` since (#58).

**Left out by Ripple on `main`** (7 of the 86): `program_names_its_line`, and the tests of the five open issues named above, two of them for rpl-r45g29 (`?` and `into()`).

**Left out by cargo-affected in Mara:** 82 tests of a changed text that `include_str!` embeds, 2 of a changed import and 1 of the order of enum variants.

### Compared with cargo-affected (a reference)

- Ripple is better at leaving no test out: 0 against 85 in Mara. Its collection is faster: 51 s against 315 s at step 90, and 67 s against 182 s at step 2. cargo-affected ran 6 tests at a time here. With its default of 32 it took 7 GB of memory and 26 GB of swap and was killed.
- Ripple is worse at the size of its selections and at the time to select: 2.7 to 3.4 s against 0.4 to 0.9 s.
- With the comparison, Ripple's selections come close to those of cargo-affected at steps 16, 22, 72 and 82, and are smaller at step 90. They stay larger where a type changes, as at step 2, because code that drops or copies the type changes too.

### Times

Each command ran alone. Steps 2 and 90: three runs of each selection. Steps 42 and 72: one. Only these four steps were timed.

| Step | Full suite | Ripple today | Prototype | cargo-affected |
| --- | --- | --- | --- | --- |
| 2 | 51.7–51.9 s | 51.8–52.0 s | 51.6 s | 48.4 s |
| 42 | 22.0 s | 22.1 s | 14.4 s | 14.5 s |
| 72 | 24.1 s | 24.0 s | 23.5 s | 23.5 s |
| 90 | 23.7–24.3 s | 23.7–24.1 s | 16.7–16.9 s | 23.2–23.3 s |

The durations of the selected tests added up fall from 570 to 559 s, 420 to 232 s, 638 to 594 s and 631 to 428 s. A machine with fewer cores should gain more. That is an inference, not a measurement.

The prototype adds 0.5 to 0.6 s for the hashes and 0.9 to 1.2 s for the comparison to a selection (measured in a clean build directory, not alone). With the leftovers of many steps in `target` it took 7 to 8 s, so a build must read only the objects of its own crates. The build after the step took 3.3 to 5.6 s. The run needs it anyway, but `select` alone needs no build today.

### Which build to compare

Correction from the review: a collection also needs the coverage map (2.1 s) and the hashes (2.8 s), so with a current `target/debug` it takes 9.8 to 17.4 s longer, not 5 to 12 s. `main` already builds the tests in `select` when the selection is bounded.

The ordinary one, hashed at collection.

| | Ordinary build | Instrumented build |
| --- | --- | --- |
| At collection | 5 to 12 s if `target/debug` is current, about 90 s in a clean checkout | nothing, the build exists |
| At selection | nothing extra if the tests run afterwards | a second build: 6.1 s (step 42), 7.7 s (step 90) |
| Disk | the hashes: 14 MB compressed as JSON, less in a compact format | objects stay in `target/ripple`, about 250 MB |

Both gave the same tests at steps 42 and 90. Both sides must be the same kind of build. If a collection already runs in a clean CI checkout, the instrumented build is the cheaper choice there.

Two builds of the same source in one directory: no difference in 79,177 functions. In two directories 54 differ, all through absolute paths from `env!`. Eight steps repeated after a clean build gave the same selections.

### What the comparison cannot see

The prototype does not fall back in these cases, although the text below says that they keep the present effect. See the misses above.

These keep the present effect:

- Files that a test or program reads when it runs, configuration, setup scripts and environment variables.
- Code that another target compiles, such as WebAssembly. An edit to a `static` there changed nothing in the compared build.
- Lines that only a panic of the standard library prints.
- Absolute paths, if the baseline comes from another directory. They only select more.
- Builds without the objects of incremental compilation, such as CI with `CARGO_INCREMENTAL=0`.

Not tried: optimized builds, other processors, macOS, and tests with coverage gaps beyond those that Ripple already selects.

### rpl-x5vw0q: solved only in the measured cases

The review found a closure in a constant that observes its line through a `#[track_caller]` method, and the comparison misses it. So the issue stays open on its own.

If compiled code decides, `changed-file` is no longer needed for a closure in a constant.

- Mara, an edit to `schema_get` in `crates/mara/src/cli/read.rs`: 169 tests today, 24 with the comparison. All 8 failing tests are among them.
- Fixture: the unrelated test is dropped. If the constant changes, the test of the closure stays selected, in Mara (4 of 4 failing tests) and in the fixture.
- Such a path has the effect `tests`, so the comparison must run for it too. The cost is that of any other selection above. Fold it into rpl-699fr0.

### rpl-h9046p: solved

The edit of `hidden` from `1u8` to `1u16` selects `size_of_hidden_type`. The test calls `size::<u8>` before and `size::<u16>` after, so its own code differs. Ripple selects 2 other tests and leaves it out.

### For rpl-ybj4e8

The path rules for killed daemons and `mara::programs interrupt::` select 8 tests at each of the timed steps. Together they last 16 s at step 2 and 10 s at the others, the longest 3.7 s. At step 2 six of them are selected without the rules too. Leaving them out made the run at most 0.6 s shorter at the four timed steps, so there is little to gain. At step 42 that run also left out eleven documentation tests, so it shows an upper limit.

### Proposed decision for selection.mara.md (withdrawn after the review)

> **Compare compiled code to find what a change affects**
>
> Coverage tells which tests ran a function. Compiled code tells which functions a change alters. If the baseline holds hashes of the compiled functions, build the tests and compare. Each hash covers the machine code of a function and the functions and data it refers to. Select every test that recorded a function that differs. If code or data without coverage differs, the functions that refer to it count as different.
>
> The comparison replaces the effect `packages` for an added function, a change outside every function, and a moved position. It also replaces the selection by file for hits outside every function. It adds tests to the other effects and never removes any.
>
> Everything it cannot explain keeps its present effect: a path that is no Rust code, a build script, code of another target, a missing or different kind of build, and a differing symbol that nothing refers to. The report says which of the two applied.
>
> A position counts unless a function of the standard library that cannot pass it on receives it. `?` and `into()` can pass it on.

### Corrected sentence for background.mara.md (withdrawn after the review)

> Static analysis is no replacement for coverage here: it stops at a started process, and most of Mara's tests start `mara`. It has another use. Comparing the compiled functions before and after a change tells what changed, and coverage still tells which tests ran it. rpl-f17z88 measured this: at 8 replayed commits of Mara it selected 41% fewer tests than the comparison of the source.

### Open doubts

- Only `?` and `into()` were tested as ways to pass a position on. Another function of the standard library could do the same.
- The sample is 40 of 2,607 dropped tests.
- The objects of incremental compilation are no stable interface, so an update of Rust can break the comparison. It must then fall back, not guess.
