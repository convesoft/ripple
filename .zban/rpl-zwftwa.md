---
title: Notice a line shift that a track_caller function reports
status: todo
type: bug
parent: rpl-9ybw0t
discovered_from: rpl-yn27zm
created_at: 2026-12-25T19:26:04Z
---

A `#[track_caller]` function can report the line of its caller. Ripple tracks a position only where the code names `line!()`, `column!()`, `Location`, or an unknown macro. A plain call such as `const X: u32 = here();` or `assert_eq!(here(), 11)` names none of them.

Measured on `fix/std-source-gaps`: a blank line above seven tests that compare `here()` with a line number made all seven fail, and `select` chose none. Two read module constants (`here()` and `matches!(here(), ..)`), four call it inside `vec!`, `format!`, `write!`, or `assert_eq!`, and one calls it in a `let`. These tests have no coverage gap, so this does not depend on that branch. `thread_local!` is fixed in rpl-yn27zm.

See [ADR-ITEM-HASHES, REQ-UNCERTAIN-CHANGES](../docs/selection.mara.md).

- [ ] Decide whether calls to a `#[track_caller]` function of the workspace count as observing a position, or document the limit.
