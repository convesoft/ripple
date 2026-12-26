---
title: Select a test that reads the Rust file of another package with include_str!
status: todo
type: bug
parent: rpl-9ybw0t
related:
  - rpl-1b88wc
  - rpl-1zfnmr
discovered_from: rpl-y45s6q
created_at: 2026-12-26T08:36:08Z
---

A crate can read a Rust file of another package as text with `include_str!`. An edit to a function of that file changes the text, but Ripple selects only the tests that ran the function, so the tests that see the text are left out. No build script takes part.

Reproduction in a workspace with the independent packages `shared` and `one`:

```rust
// shared/src/lib.rs
pub fn value() -> u8 { 1 }
#[test] fn own() { assert!(value() > 0); }
// one/src/lib.rs
#[test] fn text() { assert!(include_str!("../../shared/src/lib.rs").contains("{ 1 }")); }
```

Collect with `--full` and change `{ 1 }` to `{ 2 }`. `select` names `shared own` only, and `cargo nextest run` fails `one text`. A path rule works around this.

`rpl-1b88wc` covers an edit outside every function of a file that another package compiles as code. `rpl-1zfnmr` covers files that a build script reads. Neither covers this case. For build scripts, Ripple counts any change to a file that rustc read, because rustc lists text and modules alike. Doing that for every crate would select the package for each edit to its own code.

The review of PR #49 found that an edit to a comment alone also changes the text. Ripple treats it as harmless, so it selects nothing, and `cargo nextest run` fails the test that reads the text. In the workspace above, start `shared/src/lib.rs` with `// 1`, let `text` assert that the included text starts with `// 1`, collect, and change the comment to `// 2`. `main` behaves the same.

- [ ] Decide how to tell text from a module, or which files to treat as text.
- [ ] Test an edit to a function and to a comment through the built binary.
