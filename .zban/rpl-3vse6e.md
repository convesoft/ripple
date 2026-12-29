---
title: Select fewer tests for a change to a file that a crate includes as text
status: todo
type: task
parent: rpl-9ybw0t
discovered_from: rpl-snqvxm
created_at: 2026-12-26T12:51:01Z
---

A file without the extension rs that a crate reads with `include_str!` or `include_bytes!` selects every test of every package that compiles it, unless a `none()` rule silences the file. That is safe and coarse. A Rust file read this way is another case and can omit tests (rpl-xa88h9).

Measured on a copy of Mara at 10968159 with Ripple d9bb3fd: an edit to `catalog.toml`, `guide.md` or `reporters.toml` selects 782 of 1,007 tests. A full run fails 10, 2 and 17 of them. Before the fix of rpl-snqvxm a path rule cut these to 24 and omitted the failing ones, so the rule was no valid shortcut.

Ripple has no evidence of which functions use the included text. Find out whether it can get some.

- [ ] Can the coverage data or the dependency information of rustc name the function or item that holds the `include_str!` call? If so, the file could select the tests that reach that item, as a change to the item itself does.
- [ ] Measure on the three Mara files what such a rule would select, and confirm with a full run that no failing test is left out. Use the playground that `AGENTS.md` describes.
- [ ] If no evidence exists, record the limit in ADR-CHANGE-EFFECTS and close this.

See [ADR-CHANGE-EFFECTS](../docs/selection.mara.md).
