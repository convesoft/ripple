---
title: Trace files that a build script reads without naming them
status: todo
type: bug
priority: low
related:
  - rpl-d90dkr
discovered_from: rpl-y45s6q
created_at: 2026-12-25T23:29:29Z
---

Ripple traces what a build script names with `rerun-if-changed`, the modules of the script, and the files of its package that are not Rust if it names no path. [ADR-CHANGE-EFFECTS](../docs/selection.mara.md) names two limits that remain:

- A script names some paths and reads another one. Cargo does not run the script again after an edit there, but a clean build generates other code.
- A script names no path and reads a Rust file of its package as text. Cargo runs it again after any edit in the package. Selecting the package for each edit to Rust code would undo the selection for every package with such a script.

- [ ] Decide whether to keep the limits. One option for the second is to count only Rust files that no crate compiled.
