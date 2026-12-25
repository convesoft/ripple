---
title: Notice a line shift in a macro that takes the name of a standard one
status: todo
type: bug
parent: rpl-9ybw0t
related:
  - rpl-zwftwa
discovered_from: rpl-yn27zm
created_at: 2026-12-25T21:08:17Z
---

Ripple trusts some standard macros, such as `format!`, not to observe their position. `POSITION_FREE_MACROS` in `items/rust.rs` compares only the spelling. A macro of the user under such a name can report its line, and a line shift then selects nothing.

`main` at 2ef6222 has this miss without a thread local:

```rust
macro_rules! here { () => { line!() } }
use here as format;

fn x() -> u32 { format!() }
#[test] fn reads() { assert_eq!(x(), 4); }
```

`collect --full` reports no gap. After a blank line above `fn x`, `select` chooses nothing and `reads` fails.

PR 39 at 108515c had the same miss with a thread local: `use std::thread_local as format;` and `format! { static X: u32 = const { here() }; }`, where `here` is a `#[track_caller]` function. `rpl-yn27zm` fixed this form by keeping the coverage gap if a local file can give such a name to another macro. Tests without a thread local have no gap to keep.

`rpl-zwftwa` covers calls to a `#[track_caller]` function under any macro. See [ADR-ITEM-HASHES, REQ-UNCERTAIN-CHANGES](../docs/selection.mara.md).

- [ ] Treat an invocation as one that observes its position if the file or its crate gives the name to another macro. `can_replace_standard_macros` finds definitions and renames.
- [ ] Decide what to do about an import of the same name from another crate, such as `use pretty_assertions::assert_eq;`. Counting it selects every such test after a line shift.
