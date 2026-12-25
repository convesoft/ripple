---
title: Investigate coverage from a workspace library loaded by a non-Rust host
status: todo
type: task
related:
  - rpl-14tydt
  - rpl-ybj4e8
created_at: 2026-12-25T10:48:12Z
---

A test can start a host other than Rust, such as Node, that loads a workspace library built as a `cdylib`. Ripple has no evidence that the library's hits reach the test that loaded it. This issue produces that evidence and a recommendation. It changes no production code and no Mara item.

Mara is the evidence for the need. Its `mara::hosts` suite has 10 tests with 244 to 279 s of summed test time on x64. They run the engine inside Node through the Node-API addon `mara-node`, which is `cdylib` only. Coverage does not see that code, so a path rule in Mara's `Cargo.toml` selects all 10 tests for any edit to the engine or CLI sources. With coverage of the addon, the `library_*` tests would be selected only when they reached the edited code. Mara tracks its side in `mara-ryb5rz`, a draft that waits for a Ripple release. The maintainer asked for this issue on 2026-12-25.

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

## Timing

The maintainer agreed on 2026-12-25 (rpl-ydm5vs) that this investigation may run before the first release if it is cheap. The feature rpl-8a2nde is proposal 14 in [ADR-CANDIDATES](../docs/product.mara.md) and waits for the first follow-up.
