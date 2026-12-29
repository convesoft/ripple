---
title: Notice a line shift under an operator or ? that calls a track_caller method
status: todo
type: bug
parent: rpl-9ybw0t
discovered_from: rpl-zwftwa
created_at: 2026-12-26T13:18:06Z
---

A call to a `#[track_caller]` function of the workspace shows only where the code names the function or method. An operator, `?`, `into()`, and `for` call a method without naming it.

Measured with Rust 1.100.0: `Err(())?` reports its own line through `#[track_caller] fn from` of `impl From<()> for Error`. So do `().into()` and an addition whose `Add::add` has the attribute. The edit "line shift under ? that calls #[track_caller]" of `reference_selection` shows the miss.

`rpl-zwftwa` compares names, so it does not find these calls. The set of names is in `src/items/names.rs`. A name such as `from` or `add` could also stand for the syntax that calls it. Counting every `+` or `?` once a workspace marks such a method can select many more tests, so measure that first. Automatic dereferencing and dropping leave no token at all.

See [ADR-ITEM-HASHES, REQ-UNCERTAIN-CHANGES](../docs/selection.mara.md).

- [ ] Count the syntax that calls a marked method, or accept the limit.
- [ ] Remove the `known-miss` of the edit in the corpus.
