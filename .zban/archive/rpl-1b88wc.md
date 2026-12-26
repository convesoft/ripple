---
title: Select the packages that compile a Rust file of another package
status: done
type: bug
parent: rpl-9ybw0t
discovered_from: rpl-1daw9m
created_at: 2026-12-25T23:27:18Z
closed_at: 2026-12-26T13:22:19Z
---

A package can compile a file with the extension `rs` that lies in another package, through `include!` or `#[path]`. An edit outside every function of that file selects the tests of the package that holds it, its dependents, and the tests with hits in the file. The tests of the package that compiles it can be left out if they have no hits there. A path rule works around this.

`rpl-1daw9m` closed the same gap for files without the extension `rs`. The baseline now records which packages compile such a file, in the table `compiled`. It does not record this for `rs` files. [ADR-CHANGE-EFFECTS](../docs/selection.mara.md) names the limit.

- [x] Decide whether an edit to such a file also selects the packages that compile it.
- [x] Test `include!` and `#[path]` across two packages through the built binary.

This follows from the code and the ADR. No run has reproduced it yet.

## Summary of Changes

An edit with a package-level cause to a Rust file now also selects each package that compiles the file, and its dependents. Such causes are code outside every function, a `const fn`, and an added function. The baseline table `compiled` records every compiling package of a Rust file if one of them is not the package nearest above it. The database format is version 4.

- A function that hits can name stays with the tests that recorded it, also if a build script reads the file.
- If a package with a `proc-macro` target compiles the file, any change to its code counts, because functions that run during compilation leave no hit. The new test failed on `main` as well.
- No rule silences such a file. A file outside every package still needs the full suite.

Proof: before the fix, the three new tests in `included_sources` whose names contain `another_package` failed. With the fix they pass, and `reference_selection` failed only on the stale `known-miss` of "constant in a Rust file that another package compiles". The key is gone.

Notes for the open issues: a recorded package can compile the file or read it with `include_str!`, since rustc lists both alike (`rpl-xa88h9`). A Rust file that only its own package reads has no record (`rpl-1zfnmr`).

Ruled out: bounding a Rust file outside every package by the recorded packages, because that would narrow a full suite and this issue closes a miss.

Mara: ADR-CHANGE-EFFECTS, ADR-BASELINE-VALUE, REQ-UNCERTAIN-CHANGES, REQ-INPUT-RULES, REQ-ITEM-CHANGES
