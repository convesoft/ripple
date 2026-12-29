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
- [ ] List what the comparison cannot see, such as a file that a test reads when it runs, or code that runs only during compilation. These keep the present effect.

## Decide

- [ ] Report a table of the steps with both counts, the cost and every omission, and recommend to build it or not. Stop if the selection does not clearly shrink or an omission cannot be ruled out.
- [ ] If it is worth building, propose a decision for [selection.mara.md](../docs/selection.mara.md) and correct the sentence on static analysis in the background to name this use. Ask the maintainer before accepting it.

See [ADR-CHANGE-EFFECTS, REQ-UNCERTAIN-CHANGES, RISK-INDIRECT-INPUTS](../docs/selection.mara.md) and [GOAL-TRUST](../docs/product.mara.md).
