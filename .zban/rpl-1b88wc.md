---
title: Select the packages that compile a Rust file of another package
status: todo
type: bug
parent: rpl-9ybw0t
discovered_from: rpl-1daw9m
created_at: 2026-12-25T23:27:18Z
---

A package can compile a file with the extension `rs` that lies in another package, through `include!` or `#[path]`. An edit outside every function of that file selects the tests of the package that holds it, its dependents, and the tests with hits in the file. The tests of the package that compiles it can be left out if they have no hits there. A path rule works around this.

`rpl-1daw9m` closed the same gap for files without the extension `rs`. The baseline now records which packages compile such a file, in the table `compiled`. It does not record this for `rs` files. [ADR-CHANGE-EFFECTS](../docs/selection.mara.md) names the limit.

- [ ] Decide whether an edit to such a file also selects the packages that compile it.
- [ ] Test `include!` and `#[path]` across two packages through the built binary.

This follows from the code and the ADR. No run has reproduced it yet.
