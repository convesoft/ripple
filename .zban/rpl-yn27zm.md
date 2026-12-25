---
title: Keep the coverage of tests that use thread_local! complete
status: in-progress
type: bug
priority: critical
parent: rpl-9ybw0t
discovered_from: rpl-4j4zz0
created_at: 2026-12-25T17:36:46Z
---

Every test that touches a `thread_local!` gets the gap `unresolved-source`, so each later `select`, `run`, and `collect --diff` runs it again. In Mara at 10968159, a full collection of 1,007 passing tests stored 496 gaps, and 493 of them name only this path:

```text
no compiled file matches /rustc/<hash>/library/std/src/sys/thread_local/native/mod.rs
```

A one-line CLI edit therefore selects 516 tests where 78 have another reason. This blocks a rollout in Mara.

The macro expands to a function of the user's crate whose source location lies in the standard library. rustc maps that location to `/rustc/<hash>/`, since the toolchain has no `rust-src`. `TestCoverage::with_losses` in `crates/cargo-ripple/src/baseline.rs` counts any unresolved file as a gap. The hit names no file that a change in the workspace can reach. The toolchain is part of the context, so a new standard library already makes the baseline incompatible.

Reproduction in an empty Git repository with a pinned 1.100.0 toolchain and `llvm-tools`:

```rust
// src/lib.rs of a package without dependencies
#[cfg(test)]
mod tests {
    thread_local! { static X: std::cell::Cell<u8> = const { std::cell::Cell::new(1) }; }
    #[test] fn local() { assert_eq!(X.get(), 1); }
    #[test] fn plain() {}
}
```

`cargo ripple collect --full --json` reports a gap for `tests::local`, and `cargo ripple select` without an edit selects it. Both forms of the macro do this, with and without `const`, on x86-64 and on emulated ARM64. Derives, `format!`, `write!`, `matches!`, `OnceLock`, and threads do not.

See [REQ-PROFILE-RECOVERY, ADR-BUILD-IDS](../docs/collection.mara.md), [ADR-BASELINE-VALUE](../docs/baseline.mara.md).

- [x] Store complete coverage for a test whose only unresolved hits lie in the standard library. Keep the gap for any other unresolved file.
- [x] Check a toolchain with `rust-src`, where the path can be a real file outside the root.
- [ ] Collect Mara again and confirm that only the tests with lost child profiles keep a gap.

## Summary of Changes

A hit in the standard library of the active toolchain no longer counts as `unresolved-source` if every condition in ADR-BASELINE-VALUE is known to hold. Any other case keeps the gap.

A review of 4896c77 found six edits that a test noticed and Ripple did not. Each has a test in `standard_library.rs` that fails there:

- A line shift changed an initializer that calls a `#[track_caller]` function. `thread_local!` is now a macro that can observe its position.
- A retry read the output that a program of another package left in the first attempt. The condition on programs now covers all attempts of a test.
- `--remap-path-prefix` gave user code the name of the standard library. The compiler wrapper now records beside each crate which package it compiled and whether a path could be renamed. Another wrapper or a replaced compiler counts as a rename.
- A parent package compiled the source of a nested package. The package nearest above a source must now be the one that compiles it. This also covers `#[path]` and `include!` of a file in another package.
- A path dependency lay in the output directory. Only the files of Ripple's own build are now exempt.
- The compiler in the sysroot failed, or could not start. Both now keep the gap.

Two more edits turned up while listing the conditions. Both selected nothing on this branch before the fix: one to a source that Git ignores, and one to a thread-local variable in an included file without the extension `rs`. Both keep the gap now and have a test.

Proof: `cargo nextest run -p cargo-ripple --test standard_library` passes 13 tests. `pnpm run checks` passes. The original reproduction leaves no gap, also with the variable inside a function.

Ruled out:

- Dropping every hit below `/rustc/`. Another toolchain or a remapped path can use it.
- Reading the compiler flags from Cargo's configuration. It misses what wrappers, profiles, and `trim-paths` add.
- Selecting tests by the programs they ran. This contradicts ADR-CHANGE-EFFECTS and five existing expectations.

Limits:

- An edit to an input outside the root of a build script that generates a thread-local variable goes unnoticed.
- After a build with a path-renaming flag, the gaps stay until `cargo clean`, even without the flag.
- A line shift anywhere above code outside the functions of a file with a module-level `thread_local!` selects the package and its dependents.
- With a compiler wrapper such as sccache, every test that uses `thread_local!` keeps its gap.

Mara: ADR-BASELINE-VALUE changed. The collection of Mara is still open.
