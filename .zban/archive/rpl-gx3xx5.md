---
title: A usual collection misses that a declared file is absent beside its programs
status: done
type: bug
priority: high
discovered_from: rpl-hpkbb3
created_at: 2026-12-25T19:35:49Z
closed_at: 2026-12-25T21:09:27Z
---

Without `--build-dir`, a collection records a declared file such as `target/tool-1.0/tool` from the ordinary target directory. Its programs lie in `target/ripple/build-<hash>/target/debug` and find no such file beside them. A program that takes another path without the file gets coverage of that path, and the baseline still fits later requests. `main` at 441ab7c does this too.

Reproduction: declare `runtime = ["target/tool-1.0/tool"]` and create that file. The program calls `second` if `../tool-1.0/tool` exists from its directory, and `first` otherwise. A test starts the program.

1. `cargo ripple collect --full` succeeds.
2. Break `second`.
3. `cargo ripple select` answers with an empty selection, but `cargo nextest run` fails.

With `--build-dir`, a collection compares both files, as ADR-BUILD-DIRECTORY describes. The same rule for the usual directory would make every baseline with a declared file in the target directory unusable, even if the tests read that file by its path. So this needs a decision.

- [x] Decide how a usual collection treats a declared file of the target directory.
- [x] Prove it with the reproduction.

## Summary of Changes

A collection now links the declared file into its private build directory ([ADR-RUNTIME-LINKS](../docs/collection.mara.md)), so the program takes the same path as in an ordinary run and the baseline describes it. If the ordinary file is missing, the instrumented place is empty too.

Proof: `an_edit_of_what_runs_only_with_the_declared_file_selects_the_test` in `crates/cargo-ripple/tests/runtime_files.rs` is the reproduction. It failed before the change with an empty selection.

Ruled out: comparing the two files after a collection, as PR 40 did for `--build-dir`. In the usual directory it would make every baseline with such a declaration unusable.
