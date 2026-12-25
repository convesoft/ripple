---
title: Publish a portable SQLite baseline without losing the previous one
status: todo
type: feature
parent: rpl-9ybw0t
created_at: 2026-12-24T21:48:51Z
---

A main checkout or CI job publishes one file that a worktree can copy. Its identity must distinguish different coverage at the same commit.

See [ADR-BASELINE, REQ-PATH-BASE, REQ-PUBLISH-BASELINE, REQ-BASELINE-IDENTITY](../docs/baseline.mara.md), [REQ-FORMAT-VERSIONS](../docs/interface.mara.md).

- [ ] Round-trip the versioned snapshot with test identities, source and item hashes, coverage, executable evidence, gaps, and collection context.
- [ ] Copy it into an equivalent tree at another path. Check a nested workspace and a tree without Git. Reject an incompatible format or path base.
- [ ] Exercise an interrupted write, a failed save, and competing writers. Verify that readers and copies see a complete snapshot and a stale writer cannot replace a newer one.

## Shared contracts

Store `baseline::Baseline` as [ADR-BASELINE-VALUE and ADR-EVIDENCE-IDENTITY](../docs/baseline.mara.md) describe. Add `baseline/store.rs` with three operations: read the `Header`, load the whole value, and publish a value against the identity the writer started from. Loading recomputes `Baseline::identity` and rejects a mismatch. Rebuilding a stored `Function` needs a constructor inside the crate for its private digests. The default path is `target/ripple/baseline.sqlite`.
