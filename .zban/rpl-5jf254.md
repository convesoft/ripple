---
title: Notice line!() in the signature or a local impl of a function that no test runs
status: todo
type: bug
parent: rpl-9ybw0t
discovered_from: rpl-zwftwa
created_at: 2026-12-29T20:27:22Z
---

A test can observe a position in a function without running it, if the position is in a type of the signature or in a constant of an `impl` in the body:

```rust
fn uncalled() -> [u8; line!() as usize] { Default::default() }
fn length<const N: usize>(_: fn() -> [u8; N]) -> usize { N }
#[test] fn reads() { assert_eq!(length(uncalled), 1); }
```

`rpl-zwftwa` gives such a function the reach `CompileTime` if it names a `#[track_caller]` function of the workspace. `line!()`, `column!()`, and `Location` still leave it with the tests that recorded it. This follows from `Extract::function` in `src/items/rust.rs`. No run has reproduced it yet.

A type such as `&Location` in a signature exposes no position, so counting the explicit positions of the signature as they are would select whole packages without need.

- [ ] Reproduce both forms in the corpus of `reference_selection`.
- [ ] Give them the effect `packages`, and measure the cost in the playground.

See [ADR-CHANGE-EFFECTS, REQ-UNCERTAIN-CHANGES](../docs/selection.mara.md).
