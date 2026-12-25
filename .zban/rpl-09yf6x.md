---
title: Keep a baseline usable when a declared runtime file is rebuilt
status: in-progress
type: bug
priority: critical
parent: rpl-9ybw0t
discovered_from: rpl-4j4zz0
created_at: 2026-12-25T22:21:08Z
---

Mara must declare its Node addon, `target/debug/libmara_node.so`, under `runtime`, so that a collection links it beside the instrumented `mara` ([ADR-RUNTIME-LINKS](../docs/collection.mara.md)). The declaration also makes the digest of the addon a context input ([ADR-CONTEXT-INPUTS](../docs/baseline.mara.md)). The addon is built from the crates of the workspace, so its digest changes with the code under test. Every rebuild then makes the baseline `incompatible`, and the full suite runs. This blocks a rollout in Mara.

Measured with 82e5380 on a copy of Mara at 10968159, profile `ci-affected`:

| State of the addon | `cargo ripple select --json -- --workspace --locked` |
| --- | --- |
| One line added to `schema_list` in `cli/read.rs`, addon from the collection | 83 tests |
| The same edit, then `nx build mara-node` | `full-suite`, `incompatible-baseline`, `runtime:target/debug/libmara_node.so` |
| The edit reverted, rebuilt addon left in place | the same `full-suite` |
| No addon, as in a fresh worktree | the same `full-suite`, the file is `missing` |
| Same commit, addon built in a second clone | `status` is `incompatible` |

Two builds of the same commit in the same directory also gave different digests, so building the addon again does not restore the baseline.

Without the declaration, `collect --full` ends with `tests-failed`, because the host tests do not find the addon. No setting of `runtime` works for Mara. Soufflé is no problem: it is pinned and copied from a cache.

Reproduction: a package with `runtime = ["target/debug/addon.so"]` and a test that asserts that `addon.so` exists beside `CARGO_BIN_EXE_app`. Write `v1` to the file and collect. An edit to one function selects its tests. Write `v2` to the file, and `select` answers `full-suite` with `incompatible-baseline`.

Ripple follows its accepted decisions here, and the full suite is safe. The fault is that one key means both "link this file" and "a change of this file voids the baseline".

Recommendation: let a project declare a file that Ripple links and does not put into the context, for a file that the workspace builds itself. The path rules for the sources of the file then select its tests, as Mara's rule for `mara::hosts` does already. The README must say that such a file needs a rule. This changes the configuration format and an accepted decision, so the maintainer decides.

Alternative: treat a changed `runtime` file as a changed path, and let a rule name its tests. The digest differs even between two builds of one commit, so `mara::hosts` would then run on nearly every selection.

- [x] Decide how a project declares a file that the workspace builds.
- [x] Record the contract in Mara, then link such a file without a context input.
- [x] Test an edit with a rebuilt file, a rebuilt file without an edit, and a missing file.
- [ ] Repeat the first four rows of the table in Mara.

## Summary of Changes

The maintainer decided that a project can declare a file that Ripple links but does not compare. The key is `built` in the `ripple` table, beside `runtime`. [ADR-BUILT-FILES](../docs/collection.mara.md) holds the contract.

- A collection links a `built` file with the mechanism of `runtime`. Its content, its absence, and a rebuild change no answer.
- The declaration is the context input `built:<path>` with the value `declared`, so a change to the list makes a baseline incompatible.
- A path outside the target directory, or one that `runtime` names too, is an error in the configuration.
- A declared path that turns out to be a directory after the build now ends the collection with `setup-failed` before the tests. For `runtime`, the context refused it after the tests.

Proof: six new tests in `crates/cargo-ripple/tests/runtime_files.rs` drive the built binary on disposable projects. All six failed before the change, because the key was unknown. `pnpm run checks` passes with the change.

Ruled out:

- Leaving the list out of the context, as for path rules. The tests of a baseline collected before the change could have taken another way through the code.
- Checking the paths while finding the context. `status` and `select` would then accept a wrong path until a baseline exists.
- Following links to the place of a `built` file, as for `runtime`. The answer would depend on what exists in the target directory, so a fresh worktree could refuse a path that the collection accepted.

Open: the table must be repeated in Mara after the merge. The lead arranges that, so the issue stays in progress.
