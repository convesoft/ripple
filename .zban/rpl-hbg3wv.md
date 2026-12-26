---
title: Run the current program after a symbolic link leads to another source file
status: todo
type: bug
priority: low
parent: rpl-9ybw0t
discovered_from: rpl-4512n3
created_at: 2026-12-26T11:49:16Z
---

After a symbolic link to a Rust file leads to another file, Cargo can keep the old program in the ordinary target directory, even if the new file is newer than the last build. `cargo ripple select` then names the right test, but `cargo ripple run` runs the old program, so the test can pass wrongly. The review of pull request 53 confirmed it.

A collection is safe: it deletes the affected outputs in its private directory, as ADR-COLLECTION-INPUTS describes. The ordinary target directory stays untouched. Plain `cargo test` has the same problem. The reference check deletes `target/debug` before the full run of its edit "link to a Rust file" for this reason.

- [ ] Decide whether `run` makes Cargo build such a package again, warns, or leaves the limit to Cargo.
- [ ] Record the decision, and cover it with a test if `run` changes.
