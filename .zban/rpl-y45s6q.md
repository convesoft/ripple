---
title: Select the tests of a package whose build script reads a changed file
status: todo
type: bug
priority: high
parent: rpl-9ybw0t
related:
  - rpl-d90dkr
discovered_from: rpl-yn27zm
created_at: 2026-12-25T21:08:04Z
---

A build script can read a file outside its package and generate code from it. An edit to that file selects at most the tests of the package that holds it. The tests of the package with the build script are left out, although Cargo runs the script again.

This does not depend on `thread_local!`. `main` at 2ef6222 has the same miss.

The workspace has the members `app` and `one`, without a dependency between them. `one` has the test `other`. `app/build.rs` emits `cargo::rerun-if-changed` for the input and writes `OUT_DIR/made.rs`:

```rust
// Generated, without a thread local
pub const KEY: u8 = 1;
// Generated, with a thread local
thread_local! { pub static KEY: u8 = const { 1 }; }

// app/src/lib.rs, or KEY.with(|k| *k) for the thread local
include!(concat!(env!("OUT_DIR"), "/made.rs"));
#[test] fn reads() { assert_eq!(KEY, 1); }
```

Run `cargo ripple collect --full --json`, change the value in the input from 1 to 2, then run `cargo ripple select --json`. `reads` fails in a full run in every row.

| Input of `app/build.rs` | `main` 2ef6222, without a thread local | PR 39 at 108515c, with a thread local |
| --- | --- | --- |
| `one/value.txt`, read as text | no gap, selects `other` | no gap, selects `other` |
| `one/helper.rs`, a module of the script through `#[path]` | no gap, selects nothing | keeps the gap, selects `reads` |
| `one/src/input.rs`, tracked, read as text | no gap, selects nothing | no gap, selects nothing |
| `app/value.txt`, ignored by Git | no gap, selects nothing | no gap, selects nothing |

`rpl-d90dkr` covers a local library that a build script calls. See [ADR-CHANGE-EFFECTS, REQ-UNCERTAIN-CHANGES](../docs/selection.mara.md). [ADR-BASELINE-VALUE](../docs/baseline.mara.md) names this limit.

- [ ] Decide which inputs to trace. Cargo records what `rerun-if-changed` names, and the compiler records the modules of the script.
- [ ] Decide what to do about an input that Git ignores, since no baseline holds its content.
- [ ] Test the four inputs through the built binary.
