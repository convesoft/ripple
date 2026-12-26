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
- No path rule explains a changed link that named a Rust file, as for any Rust file. A rule can still explain a link without the extension `rs` or a link to a directory, as in `rpl-1daw9m`.
- As in `rpl-1daw9m`, no comparison notices a link that Git ignores or that lies outside the root. An ignored one now keeps the `thread_local!` gap.
- If a changed link lies in no local package, the full suite runs.

Proof: `cargo nextest run -p cargo-ripple --test linked_sources` passes with 7 cases. On `main`, 5 of them fail. The other 2 check that an edit to a linked file and a workspace without links still select by function. `pnpm run checks` passes with 365 nextest cases and 29 Node tests.

Ruled out:

- Finding a changed link by comparing contents. An edit to the target changes the content at the link as well, and two targets can have equal content.
- Mapping the functions of the old target to those of the new one.

A chain that passes through a link without the extension `rs` still selects the whole package after an edit to the file at its end, as on `main`. `rpl-sfw7sr` tracks that Cargo does not build again if the new target is older than the last build.

Mara items: ADR-CHANGE-EFFECTS, ADR-BASELINE-VALUE, ADR-EVIDENCE-IDENTITY, REQ-UNCERTAIN-CHANGES, REQ-ITEM-CHANGES.
