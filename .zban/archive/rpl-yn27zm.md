---
title: Keep the coverage of tests that use thread_local! complete
status: done
type: bug
priority: critical
parent: rpl-9ybw0t
discovered_from: rpl-4j4zz0
created_at: 2026-12-25T17:36:46Z
closed_at: 2026-12-25T22:21:38Z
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
- [x] Collect Mara again and confirm that only the tests with lost child profiles keep a gap.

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

A second review of 108515c measured seven more misses. The yardstick is a test without a gap: a test with a thread local must be as safe as the same test without one on `main`. Fixed here, each with a test in `standard_library.rs` that fails at 108515c:

- `RUSTC`, `CARGO_BUILD_RUSTC`, or `build.rustc` can name a script that renames paths. Any of them keeps the gap now.
- The record of an older build stood in for a missing one. Each artifact of the current build now needs its own record, matched by the file that Cargo reports.
- A source with an em space in its name was dropped. Ripple now splits rustc's dependency file only at plain spaces, and a listed file that does not exist keeps the gap.
- `use std::thread_local as format;` hid the macro behind a trusted name. A local file that can give such a name to another macro keeps the gap for the whole build.
- A compiler that reports no commit no longer makes its installed sources count.

`main` has the other three without a thread local, so they are separate issues with both measurements: `rpl-1daw9m` (constant in an included file), `rpl-y45s6q` (input of a build script), and `rpl-0y4z4e` (evidence lost in a refresh). `rpl-2q5gf8` tracks the macro name for tests without a thread local.

Proof: `cargo nextest run -p cargo-ripple --test standard_library` passes 18 tests. `pnpm run checks` passes. The original reproduction leaves no gap, also with the variable inside a function, and an unchanged tree selects nothing.

Ruled out:

- Dropping every hit below `/rustc/`. Another toolchain or a remapped path can use it.
- Reading the compiler flags from Cargo's configuration. It misses what wrappers, profiles, and `trim-paths` add.
- Selecting tests by the programs they ran. This contradicts ADR-CHANGE-EFFECTS and five existing expectations.

Limits:

- User code disguised as the standard library on purpose, for example by a toolchain whose compiler is a script, goes unnoticed.
- A macro of another crate under a trusted name, such as `format`, that declares a thread-local variable goes unnoticed.
- `#[macro_use] extern crate` of any crate but the standard ones keeps the gap of every test that uses `thread_local!`, as does a local macro under a trusted name.
- After a build with a path-renaming flag, the gaps stay until `cargo clean`, even without the flag.
- A line shift anywhere above code outside the functions of a file with a module-level `thread_local!` selects the package and its dependents.
- With a compiler wrapper such as sccache, or a setting that names the compiler, every test that uses `thread_local!` keeps its gap.

Mara: ADR-BASELINE-VALUE changed.

Measured in Mara at 10968159 with 82e5380: `collect --full` passed 1,007 tests and stored 6 gaps, all `lost-hits` from a lost child profile. None is `unresolved-source`. rpl-4j4zz0 has the tables.
