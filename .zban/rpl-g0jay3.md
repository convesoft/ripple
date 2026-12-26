---
title: Select the tests of a Rust file whose symbolic link leads elsewhere
status: todo
type: bug
priority: high
parent: rpl-9ybw0t
discovered_from: rpl-1daw9m
created_at: 2026-12-26T08:14:09Z
---

A package compiles `src/a.rs`, a symbolic link to `one.rs`. If the link then leads to `two.rs`, `select` leaves out the test that runs its function.

```rust
// src/one.rs
pub fn f() -> u8 { 1 }
// src/two.rs
pub fn f() -> u8 { 2 }
// src/lib.rs
mod a;
#[test] fn calls_a() { assert_eq!(a::f(), 1); }
```

Run `cargo ripple collect --full`, then `ln -sfn two.rs src/a.rs`, commit, and run `cargo ripple select --json`. It selects nothing, although `calls_a` would now fail. A temporary test through the built binary showed the empty selection on the branch of `rpl-1daw9m`.

The likely cause is that hits name the real file `src/one.rs`, while the changed path is `src/a.rs`. No test recorded a function under that path.

`rpl-1daw9m` closed this for links to files without the extension `rs`, and for links to directories.

- [ ] Select the tests that ran code through the link.
- [ ] Test this through the built binary, with a refresh by `collect --diff`.
