---
title: Notice a changed variable that the build script of a dependency names
status: todo
type: bug
discovered_from: rpl-5pmrm6
created_at: 2026-12-26T13:25:41Z
---

A build script of a registry or Git dependency can name a variable with `rerun-if-env-changed` too, such as the scripts of `-sys` crates. Ripple reads the output of local scripts only: `BuildConfig::output` in `crates/cargo-ripple/src/build/output.rs` skips a run whose package is not local. So a changed variable leaves the baseline usable, although Cargo builds the dependency again.

Reproduced with a Git dependency under `CARGO_HOME`. Its script names `DEP_KEY` and generates `pub const KEY: u8` from it, and the test of the only workspace member asserts `dep::KEY == 1`. After `cargo ripple collect --full`, `DEP_KEY=2 cargo ripple select` selects 0 tests, and `DEP_KEY=2 cargo nextest run` fails `reads`. Until this is fixed, the user can declare the variable under `environment`.

[ADR-CONTEXT-INPUTS](../docs/baseline.mara.md) records the variables of local scripts as `build-env:<name>`.

- [ ] Decide whether the variables of all scripts count. Scripts that use `cc` name many, such as `CC` and `CFLAGS`, and each changed one then makes the baseline incompatible.
- [ ] Test it through the built binary with a Git dependency.
