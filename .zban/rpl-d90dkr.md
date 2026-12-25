---
title: Widen a change to a local library that build scripts or procedural macros call
status: todo
type: bug
discovered_from: rpl-q4gfrw
created_at: 2026-12-25T14:02:45Z
---

A local package can be a build dependency, or a dependency of a package with a `proc-macro` target. Its ordinary functions then run during compilation and leave no hit. An edit to one selects only the tests that recorded it, so affected tests can be left out.

[ADR-CHANGE-EFFECTS](../docs/selection.mara.md) handles the build script and the procedural macro package themselves, and names this case as a limit that needs a rule. `LocalPackages::compiling_with` in `config/packages.rs` decides which files count.

Recommendation: treat every Rust file of a local package that a build dependency or a `proc-macro` package reaches through normal dependencies like a file of a procedural macro package. `cargo metadata` gives the `kind` of each dependency.

- [ ] Decide whether to widen these changes or keep the limit.
- [ ] Test an edit to a function of a build dependency and of a library that a procedural macro calls.
