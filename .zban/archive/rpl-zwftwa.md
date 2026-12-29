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

See [ADR-ITEM-HASHES, REQ-UNCERTAIN-CHANGES](../../docs/selection.mara.md).

- [x] Decide whether calls to a `#[track_caller]` function of the workspace count as observing a position, or document the limit.

## Summary of Changes

Calls to a `#[track_caller]` function of the workspace count as observing a position. `src/items/names.rs` gathers the marked names, and the imports that rename them, from all Rust files before `WorkspaceSnapshot::capture` parses any file. It reads declarations, receivers, and uses from the syntax tree, in patterns and signatures too, and no variable hides a name. It scans tokens only for the names that imports give, in macros, and in code that syn does not parse. If a signature names such a function, or a function with a local `impl` does, a moved position selects the package, because a test can observe it without running the function. `RustSource::parse_in` then gives code that uses such a name an explicit position over all of its tokens. The stored format is unchanged. Another build of Ripple collected any older baseline, so it is incompatible, and `select` falls back to the full suite.

Items: ADR-ITEM-HASHES (extended), REQ-UNCERTAIN-CHANGES, ADR-CHANGE-EFFECTS.

Proof: `cargo nextest run -p cargo-ripple --test item_changes --test workspace_changes --test selection --test reference_selection`. With the fix, the reference check first failed only on the stale `known-miss` of "line shift under #[track_caller]". It passes without the key and with new edits for the seven forms, called from another package.

Measured with Rust 1.100.0:

- A function pointer, and a trait object whose trait lacks the attribute, report the definition. So a definition counts as a use of its own name.
- An inner attribute `#![track_caller]` works, and so does the attribute on only the trait's declaration or only an implementation.
- `?`, `into()`, and operators report the caller through a marked method without naming it. This is `rpl-r45g29`.

The first review of pull request 61 found five missed calls and one needless selection. All came from guessing the syntax from tokens: a later variable of the same name, `as/* comment */`, braces in the generics before `&self`, a return type `fn()` before `#![track_caller]`, two Unicode spellings of one name, and an unused import in a function. The same class also held a variable of another scope (`else`, another arm, a nested item, a block with its own import), a variable that `cfg` removes, and `#[cfg(here)]`. `item_changes` tests each, and the edit "line shift under #[track_caller] behind unusual syntax" compares the review's cases with a full run.

The second review found four more missed calls: a variable of a match arm or a closure hid a call inside its own pattern, the pattern of a `for` loop was not read, and a call in the signature of a function that no test runs reached nobody. It also found two needless selections. Both reworks had tried to tell when a variable hides the function, so the lead ruled that no variable does. `names.rs` went from 418 to 245 lines, and the dependency `unicode-normalization` is gone: all names with a letter outside ASCII count as the same. The edits "line shift under #[track_caller] in patterns" and "line shift under #[track_caller] in the signature of an uncalled function" compare the new cases with a full run. `#[cfg(any(test, track_caller))]` no longer counts as the attribute.

The third review found three more missed calls, each also missed on `main`: a local `impl` that a macro passes on, a local static that other code reads by its symbol, and an import in a script whose first line holds `/*`. Ripple now finds such declarations in the arguments of macros and in attributes. This also fixes a plain edit of such a declaration, which selected no test. In Mara, no further function counts as having such a declaration.

The fourth review found that `#!/* comment */[allow(..)]` looked like a script line, so its file lost the imports on that line. Ripple now reads a file that starts with `#!` with and without its first line. The review also found that the words inside `#[cfg(no_mangle)]` on a statement count as a declaration. That only selects more tests, so it stays.

Cost in Mara at 1647e40a: 909 of 3,996 functions gain a position, and 3 files outside their functions. The version that tracked variables gave 583 and 1. Reading the names took 0.10 to 0.14 s in a release build, since only files with the attribute are parsed twice.

Compared on Mara's replay branch with builds of 9072996 (`main`) and dcfe9e9 (this change), and a baseline from each on the state before step 90. Each step was applied alone to that state. No selection lost a test.

| Edit | `main` | This change |
| --- | --- | --- |
| Step 90, 91, 92, 97 | 782, 785, 780, 299 | the same |
| Blank line at the top of `crates/mara/tests/support/corpus.rs` | 6 | 6 |
| Of `crates/mara/tests/programs/faults.rs` | 6 | 16 |
| Of `crates/mara/src/rules/explain.rs` | 15 | 74 |
| Of `crates/mara-engine/src/document.rs` | 14 | 665 |
| Of `crates/mara/src/cli/query.rs` | 14 | 779 |

The 10 tests of `faults.rs` call marked helpers. The rest only shares names with marked helpers of Mara's tests: a closure `refused` in `parse_within`, the method `diagnostics`, variables `rows` and `after`, and the functions `gate` and `report` in a constant of `query.rs`. `rpl-hdykmv` tracks a narrower rule.

Ruled out:

- Reading declarations from tokens, and tracking which variable hides a function. See the findings above.
- Keeping the syntax trees of the files to parse each once. It would save the second parse, but hold every tree in memory.
- Counting the name wherever it stands. It gave 1,117 functions and 14 files a position, also through fields and methods such as `str::replace`.
- Leaving out fields and path prefixes in the arguments of macros. It saved 12 of about 1,020 functions, counting those that had a position before.
- Hashing only the position of the name. It misses `let f = here;` with a call on a later line, and `<S as T>::here()` broken before the name.
- Counting imports and declarations. Neither calls anything, and a shift would select the package.
