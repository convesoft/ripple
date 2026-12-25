---
title: Select the tests that read a declaration from an included file without the extension rs
status: todo
type: bug
priority: high
parent: rpl-9ybw0t
discovered_from: rpl-yn27zm
created_at: 2026-12-25T21:07:57Z
---

`include!` can take a file without the extension `rs`. Ripple sees no Rust items there. If the file also holds a function that a test ran, an edit selects only the tests with hits in the file. A test that reads a constant from it is left out.

This does not depend on `thread_local!`. `main` at 2ef6222 has the same miss.

```rust
// src/defs.in
pub fn one() -> u8 { 1 }
const N: u8 = 1;

// src/lib.rs, without a thread local
include!("defs.in");
fn n() -> u8 { N }
#[test] fn reads() { assert_eq!(n(), 1); }
#[test] fn calls() { assert_eq!(one(), 1); }

// The variant with a thread local replaces n() with
thread_local! { static KEY: u8 = const { N }; }
```

Run `cargo ripple collect --full --json`, change `N` to 2, then run `cargo ripple select --json`.

| Binary | Fixture | Gaps | Selected after the edit | Fails in a full run |
| --- | --- | --- | --- | --- |
| `main` 2ef6222 | without a thread local | none | `calls` | `reads` |
| PR 39 at 108515c | with a thread local | none | `calls` | `reads` |

See [ADR-CHANGE-EFFECTS, REQ-UNCERTAIN-CHANGES](../docs/selection.mara.md).

- [ ] Select every test that an edit to such a file can affect, for example by treating a compiled file without items as a change to its whole package.
- [ ] Test both fixtures through the built binary.
