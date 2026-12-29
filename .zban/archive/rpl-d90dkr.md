---
title: Widen a change to a local library that build scripts or procedural macros call
status: done
type: bug
discovered_from: rpl-q4gfrw
created_at: 2026-12-25T14:02:45Z
closed_at: 2026-12-26T13:22:10Z
---

A local package can be a build dependency, or a dependency of a package with a `proc-macro` target. Its ordinary functions then run during compilation and leave no hit. An edit to one selects only the tests that recorded it, so affected tests can be left out.

[ADR-CHANGE-EFFECTS](../docs/selection.mara.md) handles the build script and the procedural macro package themselves, and names this case as a limit that needs a rule. `LocalPackages::compiling_with` in `config/packages.rs` decides which files count.

Recommendation: treat every Rust file of a local package that a build dependency or a `proc-macro` package reaches through normal dependencies like a file of a procedural macro package. `cargo metadata` gives the `kind` of each dependency.

- [x] Decide whether to widen these changes or keep the limit.
- [x] Test an edit to a function of a build dependency and of a library that a procedural macro calls.

## Summary of Changes

An edit to a function of a local library now selects the packages whose compilation can call it, with their dependents. `LocalPackages::calling` finds them: the package with a build dependency that reaches the library through normal dependencies, and the package of a procedural macro that does. Tests that use the library as a normal dependency are still selected by what they recorded. The baseline format is unchanged.

Decisions:

- `compiling_with` keeps its meaning. A path that it names also selects every dependent of the package of the path. That would select every user of a library that one build script calls, so the new packages count like those whose build script reads the file.
- Optional dependencies and those of other targets count. Development dependencies do not.
- A package that enters through `paths`, `[patch]`, or `[replace]` always counts, and an edit selects every local package.
- No rule silences these files. This holds only for Rust files. Data of such a library keeps its rules.

Proof: `cargo nextest run -p cargo-ripple --test selection --test reference_selection`. With the fix and the old corpus, `reference_selection` failed because `known-miss` listed `expanded reads` and `generated reads`, which are selected now. The key is gone.

Implements ADR-CHANGE-EFFECTS and REQ-UNCERTAIN-CHANGES.
