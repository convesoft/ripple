---
title: Limit coverage instrumentation to crates that can compile local code
status: done
type: feature
parent: rpl-9ybw0t
created_at: 2026-12-24T21:48:06Z
closed_at: 2026-12-25T08:38:03Z
---

Instrumenting every dependency made Mara's full collection expensive. A blanket exclusion can also lose local code that reaches a different crate through generics or macros.

See [ADR-INDEPENDENT-IMPLEMENTATION](../docs/decisions.mara.md), [REQ-INSTRUMENTATION](../docs/collection.mara.md).

- [x] Build a disposable workspace with a path dependency, vendored code, and external dependencies. Check which crates receive coverage flags, including transitive dependents.
- [x] Exercise an existing compiler wrapper. Keep the instrumented build separate from ordinary builds.
- [x] Verify that the source index retains local inputs and omits generated files in build output directories.

## Summary of Changes

The `build` module now prepares an instrumented build with its own target and build directories. `BuildConfig::command` starts Cargo or nextest against it. `BuildConfig::build` returns the test binaries, executables, shared libraries and local source files.

The executable doubles as a private `RUSTC_WRAPPER`, started through a link named `ripple-rustc-wrapper`. It adds `-C instrument-coverage` to local crates and to registry or Git packages that depend on them, then starts the user's wrapper. Ordinary invocations behave as before.

[REQ-INSTRUMENTATION](../../docs/collection.mara.md) is Accepted. Five tests in `crates/cargo-ripple/tests/instrumented_build.rs` verify it with real Cargo, nextest and LLVM tools. They cover member, path, vendored, registry, Git and transitive packages, every way to configure a wrapper, nextest reuse and an ordinary build before and after collection.

`pnpm run checks` passed with 13 tests. The Mara revision comparison against `55ab5f4` completed without losses. Each of these deliberate faults failed at least one test: dropping transitive dependents, trusting the package source alone, skipping vendored code, instrumenting everything, sharing a build directory, dropping the user's wrapper, instrumenting nested Cargo runs, keeping profiles and keeping generated files.

Ruled out:

- Package sources from `cargo metadata`. Vendored packages report a registry source, so the check uses the path under Cargo's home.
- Replacing `RUSTC`. A compiler cache would not see the coverage flag and could serve instrumented objects to ordinary builds.
- `CARGO_TARGET_DIR`. Tests that start Cargo would inherit it.
- Dependency files next to each artifact. Cargo copies some executables without them.

Limits:

- `cargo config get` is unstable. Ripple enables it for that one process to find a configured wrapper and stops if it fails.
- A change to the wrapper or to the instrumented external packages starts a new build directory. Old ones stay until `cargo clean`.
- `sources` can include inputs from an earlier build of the same target with other features.
- Only Cargo 1.100 was tested.

## Review Follow-up

Two reviews of `32bb521` found four defects and one log concern. Each defect failed a test in `instrumented_build.rs` before its fix.

- Tests that start Cargo now use the same wrapper as under ordinary nextest. Ripple passes its wrapper through `--config`, which tests do not inherit. When the user sets `RUSTC_WRAPPER`, Ripple passes its original value to tests through Cargo's `[env]` configuration.
- `BuildConfig::replaced_variables` returns the variables Ripple changes with the user's values. An attribution runner can apply them to restore the ordinary environment.
- An example has its own `ArtifactId::Example` key, so it no longer collides with an executable of the same name. Existing keys are unchanged.
- JSON printed by a procedural macro no longer fails the build. An invalid `compiler-artifact` message is still an error, reported after Cargo's output ends.
- A path dependency inside Cargo's cache stays in `BuildOutput.sources`.
- Test failures print the program, arguments and standard error without the environment.

`pnpm run checks` passed with 17 tests. The Mara revision comparison against `55ab5f4` completed without losses.

Ruled out: relying on the target runner alone to restore the environment. Plain `cargo nextest run` through `BuildConfig::command` would still bypass nested configuration.

Limit: Cargo exports the active wrapper to build scripts as `RUSTC_WRAPPER`. If the user has no wrapper, a build script that starts Cargo in another workspace still bypasses that workspace's configured wrapper.

### Nested Cargo builds

A relative `RUSTC_WRAPPER` names a program in each workspace. The regression test supplies different programs at the same path and a shared dependency outside both workspaces. At `d984c34` the nested build used the outer wrapper for both crates. Passing a relative path directly to the compiler also failed because Cargo compiles dependencies in other directories. Each Cargo invocation now resolves the path once for its own build.

`pnpm run test` passed all 25 tests after merging nextest discovery. In disposable copies, the cold build instrumented the outer package and its dependency, and a forced environment assertion failure kept a synthetic secret out of both nextest output and JUnit.
