---
title: Drop the gap of a thread-local variable when another package compiles its Rust file
status: todo
type: task
priority: low
parent: rpl-9ybw0t
discovered_from: rpl-1b88wc
created_at: 2026-12-26T13:22:19Z
---

If a package compiles a Rust file that lies in another package, every test with a `thread_local!` of that build keeps the gap `unresolved-source`, so each selection includes it. `BuildOutput::traceable` asks whether the package nearest above each source compiles it.

Since `rpl-1b88wc`, an edit outside every function of such a file selects each package that compiles it, and no rule silences the file. The reason for the condition may be gone for Rust files. The test `a_file_compiled_by_the_package_around_its_own_keeps_the_gap` records the present behavior. This costs time and leaves out no test.

- [ ] Decide whether the condition in ADR-BASELINE-VALUE, in [baseline.mara.md](../docs/baseline.mara.md), can count the recorded packages.
- [ ] Test a changed `thread_local!` in such a file through the built binary.
