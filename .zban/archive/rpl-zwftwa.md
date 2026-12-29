---
title: Notice a line shift that a track_caller function reports
status: done
type: bug
parent: rpl-9ybw0t
discovered_from: rpl-yn27zm
created_at: 2026-12-25T19:26:04Z
closed_at: 2026-12-26T13:25:53Z
---

A `#[track_caller]` function can report the line of its caller. Ripple tracks a position only where the code names `line!()`, `column!()`, `Location`, or an unknown macro. A plain call such as `const X: u32 = here();` or `assert_eq!(here(), 11)` names none of them.

Measured on `fix/std-source-gaps`: a blank line above seven tests that compare `here()` with a line number made all seven fail, and `select` chose none. Two read module constants (`here()` and `matches!(here(), ..)`), four call it inside `vec!`, `format!`, `write!`, or `assert_eq!`, and one calls it in a `let`. These tests have no coverage gap, so this does not depend on that branch. `thread_local!` is fixed in rpl-yn27zm.

See [ADR-ITEM-HASHES, REQ-UNCERTAIN-CHANGES](../docs/selection.mara.md).

- [x] Decide whether calls to a `#[track_caller]` function of the workspace count as observing a position, or document the limit.

## Summary of Changes

Calls to a `#[track_caller]` function of the workspace count as observing a position. `src/items/names.rs` gathers the marked names, and the imports that rename them, from all Rust files before `WorkspaceSnapshot::capture` parses any file. It reads declarations, receivers, imports, and uses from the syntax tree, and keeps track of the variables in scope. It scans tokens only in macros and in code that syn does not parse. `RustSource::parse_in` then gives code that uses such a name an explicit position over all of its tokens. The stored format is unchanged. A baseline from before this change holds no such position, so a file selects more tests at its first edit and never fewer.

Items: ADR-ITEM-HASHES (extended), REQ-UNCERTAIN-CHANGES, ADR-CHANGE-EFFECTS.

Proof: `cargo nextest run -p cargo-ripple --test item_changes --test workspace_changes --test selection --test reference_selection`. With the fix, the reference check first failed only on the stale `known-miss` of "line shift under #[track_caller]". It passes without the key and with new edits for the seven forms, called from another package.

Measured with Rust 1.100.0:

- A function pointer, and a trait object whose trait lacks the attribute, report the definition. So a definition counts as a use of its own name.
- An inner attribute `#![track_caller]` works, and so does the attribute on only the trait's declaration or only an implementation.
- `?`, `into()`, and operators report the caller through a marked method without naming it. This is `rpl-r45g29`.

Cost in a copy of Mara at 1647e40a: 583 of 3,996 functions gain a position (484 in test files), and 1 file outside its functions. Reading the names took about 0.22 s for 294 files in a release build, because files with the word `as` are parsed twice.

The review of pull request 61 found five missed calls and one needless selection. All came from guessing the syntax from tokens: a later variable of the same name, `as/* comment */`, braces in the generics before `&self`, a return type `fn()` before `#![track_caller]`, two Unicode spellings of one name, and an unused import in a function. The same class also held a variable of another scope (`else`, another arm, a nested item, a block with its own import), a variable that `cfg` removes, and `#[cfg(here)]`. `item_changes` tests each, and the edit "line shift under #[track_caller] behind unusual syntax" compares the review's cases with a full run.

Compared on Mara's replay branch, step 90, with the builds of d79596c (`main`) and bebbbf0 and a baseline from each. The step selects the same 782 tests, because it already widens to whole packages. On the state before it, a blank line at the top of `crates/mara/tests/programs/faults.rs` selects 6 tests with `main` and 16 with this change (8.9 s and 15.8 s on a busy machine). The 10 more tests are in functions that call helpers with the attribute. A blank line at the top of `crates/mara/src/rules/explain.rs` selects the same 15 tests (14.3 s and 11.8 s).

Ruled out:

- Reading declarations and variables from tokens. See the findings above.
- Keeping the syntax trees of all files to parse each file once. It would save the second parse, but hold every tree in memory.
- Counting the name wherever it stands. 1,117 functions and 14 files gained a position, mostly through variables, fields, and methods such as `str::replace`.
- Hashing only the position of the name. It misses `let f = here;` with a call on a later line, and `<S as T>::here()` broken before the name.
- Counting imports and declarations. Neither calls anything, and a shift would select the package.
