---
title: Notice a changed type behind impl Trait in a return type
status: todo
type: bug
parent: rpl-9ybw0t
related:
  - rpl-f17z88
  - rpl-699fr0
discovered_from: rpl-1b88wc
created_at: 2026-12-29T19:45:30Z
---

The body of a function that returns `impl Trait` chooses a type that callers and other code can observe without running the function: its size, its alignment, and whether it is `Send`. Ripple treats an edit to the body as a change of that function alone and selects only the tests that ran it.

```rust
pub fn hidden() -> impl std::fmt::Display { 1u8 }

// In another crate. The test never calls `hidden`.
fn size<T>(_: fn() -> T) -> usize { size_of::<T>() }
#[test] fn hidden_type() { assert_eq!(size(base::shapes::hidden), 1); }
```

After `1u8` becomes `1u16`, `select` chooses no test and `hidden_type` fails. `main` at d79596c has this miss. The review of pull request 60 found it with a file that a procedural macro compiles too, but neither the macro nor the shared file is needed. The edit "hidden return type" in the corpus of `reference_selection` records it.

- [ ] Find the functions whose body decides a type that others can see. An `async fn` and an `impl Trait` in a trait method probably belong here. Test both.
- [ ] Give an edit to such a body an effect that reaches these tests, and measure in the playground how many more tests that selects. If rpl-699fr0 is built, check first whether comparing compiled code already sees the change, because the size is a constant in the code of the test.
- [ ] Remove the `known-miss` from the corpus.

See [ADR-CHANGE-EFFECTS, REQ-UNCERTAIN-CHANGES](../docs/selection.mara.md).
