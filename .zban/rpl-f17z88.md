---
title: Prototype a comparison of compiled code to find what a change affects
status: todo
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

- [ ] For each step, record what Ripple selects now and what the comparison would select.
- [ ] Decide which build to compare. The instrumented build matches the coverage but must then be compiled for each selection. The ordinary build must be kept or hashed at collection, and compiled for it first if it is missing: `collect --full` in a clean checkout leaves no `target/debug`. Report the time and disk use of the choice.
- [ ] Compare two builds of the same source first. They must show no difference. Look at symbol names, crate hashes, codegen units and absolute paths.
- [ ] Handle line numbers in panic messages and in `line!()`, which change with every shift. Do not hide a line that a test can observe.
- [ ] Look for tests that it would leave out wrongly. Run the edits of `reference_selection`, and new ones that add a function, change a constant, a `static`, an import, a type's layout and a trait implementation, and remove an implementation. Confirm each with a full run that shows which tests fail.
- [ ] Compare with cargo-affected, to learn whether Ripple can become clearly better than it. The maintainer added this on 2026-12-29. The section below says how.
- [ ] List what the comparison cannot see, such as a file that a test reads when it runs, or code that runs only during compilation. These keep the present effect.

## Decide

- [ ] Report a table of the steps with the counts, the cost and every omission of all three selections, and recommend to build it or not. Say plainly where Ripple is better than cargo-affected, where it is worse, and what the static analysis would change. Stop if the selection does not clearly shrink or an omission cannot be ruled out.
- [ ] If it is worth building, propose a decision for [selection.mara.md](../docs/selection.mara.md) and correct the sentence on static analysis in the background to name this use. Ask the maintainer before accepting it.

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
