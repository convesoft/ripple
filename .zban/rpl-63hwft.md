---
title: Investigate coverage from a workspace library loaded by a non-Rust host
status: todo
type: task
priority: deferred
tags:
  - deferred
blocked_by:
  - rpl-ydm5vs
related:
  - rpl-14tydt
  - rpl-ybj4e8
created_at: 2026-12-25T10:48:12Z
---

A test can start a host other than Rust, such as Node, that loads a workspace library built as a `cdylib`. Ripple has no evidence that the library's hits reach the test that loaded it. This issue produces that evidence and a recommendation. It changes no production code and no Mara item.

Mara prompted this issue. Its `mara::hosts` suite has 10 tests that run the engine inside Node through the Node-API addon `mara-node`, which is `cdylib` only. Coverage does not see that code, so a path rule in Mara's `Cargo.toml` selects all 10 tests for any edit to the engine or CLI sources. Coverage of the addon could narrow at most `library_timing`, 5 s of 244 s on x64, and that is not established. The other `library_*` tests also load a browser package, end daemons with `SIGKILL`, or never load the addon. The Mara thread recommends cancelling Mara's issue `mara-ryb5rz`.

See [REQ-INSTRUMENTATION, REQ-ATTRIBUTION, ADR-BUILD-IDS, RISK-LOST-CHILD](../docs/collection.mara.md), [RISK-INDIRECT-INPUTS](../docs/selection.mara.md).

## Known on 2026-12-25

Checked in Ripple at `cf30664`.

- `shared_libraries` in `crates/cargo-ripple/src/build/output.rs` keeps every dynamic library that Cargo reports for an instrumented package. Collection matches profiles to those files by build ID.
- `crates/cargo-ripple/tests/coverage_collection.rs` proves this for a `dylib` that a Rust executable links. `crates/cargo-ripple/tests/instrumented_build.rs` finds `libapp.so` for a package with `rlib` and `cdylib` whose tests link the `rlib`. No test loads a `cdylib` from a process that is not Rust.
- Ripple builds with `cargo test --no-run` and takes the libraries Cargo reports.
- A profile that names a build ID Ripple did not build makes the attempt incomplete. An addon instrumented by a separate build would therefore not map.

Reported by the Mara thread from reading source, not rechecked here.

- cargo-affected at `c21ef98` cannot do this. `non_test_executables` in its `src/collect.rs` keeps only nextest's `bin-exe` entries. Its instrumented build left Mara's link to the uninstrumented addon untouched and emitted no `.so` for `mara-node`.
- Mara's host tests already pass `LLVM_PROFILE_FILE` to the processes they start. They hard-link the addon into an installation, and Node loads it from the path in `MARA_NODE_ADDON`. Vitest runs the tests with `maxWorkers: 1`.

## Tasks

Use a disposable project with a `cdylib`-only package that Node loads from a test under nextest. Answer each question on Linux x86-64 and ARM64.

- [ ] Does `cargo test --no-run` emit the `.so` of a `cdylib`-only package that no Rust target depends on? If not, record which Cargo invocation builds it with the same instrumentation and the same build ID inputs.
- [ ] Does the profile written by the Node process carry the library's build ID, so that ADR-BUILD-IDS matches it to the built file?
- [ ] Does the process that loads the library exit normally and write a profile? Repeat with a Vitest worker under `maxWorkers: 1`, as in Mara. If the worker is killed first, add it as a case to rpl-ybj4e8.
- [ ] Check that the hits land on the attempt that started the host and that a test which never loads the library gets none.
- [ ] Record the evidence here. Recommend whether the feature issue can proceed and what it must build, report, and test. Name the changes it would need in REQ-INSTRUMENTATION and REQ-ATTRIBUTION.

WebAssembly loaded by a browser is out of scope. RISK-INDIRECT-INPUTS keeps it on explicit rules.

## Status

The maintainer decided on 2026-12-25 (rpl-ydm5vs) to keep the feature rpl-8a2nde on its merit for any workspace. Mara's small gain lowers the priority, so this has low priority and does not run ahead of first-release work. It is proposal 14 in [ADR-CANDIDATES](../docs/product.mara.md), "Investigate later".

The maintainer decided on 2026-12-29 that this waits until after the first release.
