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

A hit in the standard library of the active toolchain no longer counts as `unresolved-source` if all of these hold:

- Its path lies below `/rustc/<commit>/library`, with the commit that `<sysroot>/bin/rustc -vV` reports, or below the `lib/rustlib/src/rust/library` of the same sysroot. Whole components count, a path with `..` never matches, and installed sources that resolve into the root do not count.
- Every local source of the build lies under the root.
- Every instrumented file that the attempt ran is a program of the test's own package.

No hit names the declaration itself. An edit to it lies outside every function, so it selects the package of the file and its dependents. The last two conditions keep the gap where that does not reach the test.

Proof: `cargo nextest run -p cargo-ripple --test standard_library` passes 5 tests. On the base, 3 of them fail with the gap: `thread_local_variables_leave_no_gap`, the same with installed sources, and `an_edited_thread_local_variable_selects_the_tests_that_use_it`. The reproduction also gave no gap with the real `rust-src` component. `pnpm run checks` passes.

Ruled out:

- Dropping every hit below `/rustc/`. Another toolchain or a remapped path can use it.
- Dropping the hit whatever the test ran. An edited variable in a program of another package then selected nothing.
- Selecting tests by the programs they ran. This contradicts ADR-CHANGE-EFFECTS and five existing expectations.

Limits: a variable in a file that another package compiles through `#[path]` or `include!`, or in a file that a build script generates from inputs outside the root, now goes unnoticed like a constant there. So does a `--remap-path-prefix` onto the exact library directory of the toolchain.

Mara: ADR-BASELINE-VALUE changed. Tests verify it with REQ-PROFILE-RECOVERY and ADR-CHANGE-EFFECTS. The collection of Mara is still open.
