---
title: Select the tests of a Rust file whose symbolic link leads elsewhere
status: done
type: bug
priority: high
parent: rpl-9ybw0t
discovered_from: rpl-1daw9m
created_at: 2026-12-26T08:14:09Z
closed_at: 2026-12-26T08:59:14Z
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

- [x] Select the tests that ran code through the link.
- [x] Test this through the built binary, with a refresh by `collect --diff`.

## Summary of Changes

The cause is confirmed. On `main` at 43370f4 the baseline holds the hit `src/one.rs` `f`. `select` reports `src/a.rs` with the effect `tests` and no covering test, and the table `compiled` is empty.

The baseline now records every symbolic link on the way to a Rust file with the packages that compiled through it, as it already did for other files. A new table `link` holds the target of each recorded link. If a link leads elsewhere, the change counts as one outside every function for those packages. It selects their tests, those of their dependents, and the tests that ran one of their programs.

- The database format version is 3. A baseline of version 2 holds no link with the extension `rs`, so it would keep the miss. Ripple refuses it and asks for a new one.
- A link that leads to another file with the same content counts too. Its tests recorded the old file.
- No path rule explains a changed link that the compiler read Rust through. The table `link` stores this for each link, so it also holds for a link to a directory, one in the middle of a path, and one without the extension `rs`. Rust means a file with the extension `rs` or one with hits. A rule can still explain a link that leads only to data.
- An absolute target below the root is stored as the relative link to the same place, so the identity does not depend on the place of the checkout. An absolute target outside the root is stored as it is.
- As in `rpl-1daw9m`, no comparison notices a link that Git ignores or that lies outside the root. An ignored one now keeps the `thread_local!` gap.
- If a changed link lies in no local package, the full suite runs.

Proof: `cargo nextest run -p cargo-ripple --test linked_sources` passes with 11 cases. On `main`, 5 of the first 7 fail. The other 2 check that an edit to a linked file and a workspace without links still select by function. The 4 cases that a review added fail at 3860d20. `pnpm run checks` passes with 369 nextest cases and 29 Node tests.

Ruled out:

- Finding a changed link by comparing contents. An edit to the target changes the content at the link as well, and two targets can have equal content.
- Mapping the functions of the old target to those of the new one.

A chain that passes through a link without the extension `rs` still selects the whole package after an edit to the file at its end, as on `main`. `rpl-sfw7sr` makes a collection build again if the new target is older than the last build. `rpl-zrnrcv` tracks links below or into an output directory.

Mara items: ADR-CHANGE-EFFECTS, ADR-BASELINE-VALUE, ADR-EVIDENCE-IDENTITY, REQ-UNCERTAIN-CHANGES, REQ-ITEM-CHANGES.
