---
title: Check the compiler's inputs against the snapshot of a collection
status: todo
type: task
priority: deferred
discovered_from: rpl-3qapr0
created_at: 2026-12-25T12:49:05Z
---

A collection compares two snapshots and the revision to notice a change while it runs. It misses three kinds of change, each of which a review reproduced. The baseline then describes code that the tests did not run. [ADR-COLLECTION-INPUTS](../docs/collection.mara.md) states this limit.

Cargo's dep-info files name every file that rustc read. Compare them with the snapshot after the build. `BuildOutput::sources` already reads these files.

- [ ] A tracked source changes while a build script blocks the build and gets its old content back during the test run. Refuse the collection.
- [ ] A crate reads an ignored file with `include!`, and the file changes during the collection. Refuse it, or store the file as an input.
- [ ] A crate reads a file outside the root with `include!`, and the file changes during the collection. Refuse it, or report that the file cannot be an input.
- [ ] Decide how to tell which content rustc read, since dep-info names paths and not content. Record the decision in Mara.
