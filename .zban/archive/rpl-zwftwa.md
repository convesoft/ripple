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

Calls to a `#[track_caller]` function of the workspace count as observing a position. `src/items/names.rs` gathers the marked names, and the imports that rename them, from all Rust files before `WorkspaceSnapshot::capture` parses any file. `RustSource::parse_in` then gives code that uses such a name an explicit position over all of its tokens. The stored format is unchanged. A baseline from before this change holds no such position, so a file selects more tests at its first edit and never fewer.

Items: ADR-ITEM-HASHES (extended), REQ-UNCERTAIN-CHANGES, ADR-CHANGE-EFFECTS.

Proof: `cargo nextest run -p cargo-ripple --test item_changes --test workspace_changes --test selection --test reference_selection`. With the fix, the reference check first failed only on the stale `known-miss` of "line shift under #[track_caller]". It passes without the key and with new edits for the seven forms, called from another package.

Measured with Rust 1.100.0:

- A function pointer, and a trait object whose trait lacks the attribute, report the definition. So a definition counts as a use of its own name.
- An inner attribute `#![track_caller]` works, and so does the attribute on only the trait's declaration or only an implementation.
- `?`, `into()`, and operators report the caller through a marked method without naming it. This is `rpl-r45g29`.

Cost in a copy of Mara at 1647e40a: 592 of 3,996 functions gain a position (491 in test files), and 1 file outside its functions. Reading the names took about 0.1 s for 294 files.

Ruled out:

- Counting the name wherever it stands. 1,117 functions and 14 files gained a position, mostly through variables, fields, and methods such as `str::replace`.
- Hashing only the position of the name. It misses `let f = here;` with a call on a later line, and `<S as T>::here()` broken before the name.
- Counting imports and declarations. Neither calls anything, and a shift would select the package.
