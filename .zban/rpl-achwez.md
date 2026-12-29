---
title: Select fewer packages after an edit to a patched local package
status: todo
type: task
priority: low
discovered_from: rpl-d90dkr
created_at: 2026-12-26T13:22:10Z
---

A local package that enters through `paths`, `[patch]`, or `[replace]` can be called by a remote build script or procedural macro. `cargo metadata --no-deps` lists no remote package, so `LocalPackages::calling` in `config/packages.rs` assumes such a call. Any edit to a function of the package then selects every local package. A workspace that patches one of its own members loses the selection by function for that member. See [ADR-CHANGE-EFFECTS](../docs/selection.mara.md).

`Cargo.lock` names the dependencies of each remote package, without their kind. If no remote package reaches the replacement, only the local dependencies count, and `cargo metadata` gives their kind. A local dependency that `[patch]` redirects has no `path` there, so match it by name.

- [ ] Decide whether the lockfile is reliable enough, also if it is missing or ignored.
- [ ] Test a patched package that no remote package names, and one that a remote package names.
