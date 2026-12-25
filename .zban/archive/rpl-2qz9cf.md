---
title: Publish a portable SQLite baseline without losing the previous one
status: done
type: feature
parent: rpl-9ybw0t
created_at: 2026-12-24T21:48:51Z
closed_at: 2026-12-25T10:28:23Z
---

A main checkout or CI job publishes one file that a worktree can copy. Its identity must distinguish different coverage at the same commit.

See [ADR-BASELINE, REQ-PATH-BASE, REQ-PUBLISH-BASELINE, REQ-BASELINE-IDENTITY](../docs/baseline.mara.md), [REQ-FORMAT-VERSIONS](../docs/interface.mara.md).

- [x] Round-trip the versioned snapshot with test identities, source and item hashes, coverage, executable evidence, gaps, and collection context.
- [x] Copy it into an equivalent tree at another path. Check a nested workspace and a tree without Git. Reject an incompatible format or path base.
- [x] Exercise an interrupted write, a failed save, and competing writers. Verify that readers and copies see a complete snapshot and a stale writer cannot replace a newer one.

## Shared contracts

Store `baseline::Baseline` as [ADR-BASELINE-VALUE and ADR-EVIDENCE-IDENTITY](../docs/baseline.mara.md) describe. Add `baseline/store.rs` with three operations: read the `Header`, load the whole value, and publish a value against the identity the writer started from. Loading recomputes `Baseline::identity` and rejects a mismatch. Rebuilding a stored `Function` needs a constructor inside the crate for its private digests. The default path is `target/ripple/baseline.sqlite`.

## Summary of Changes

`crates/cargo-ripple/src/baseline/store.rs` has `read_header`, `load`, and `publish`. `baseline/store/tables.rs` holds the SQL. A writer locks `<baseline>.lock`, compares the identity, writes and loads back a temporary file, flushes it, and renames it over the baseline. Readers use SQLite's immutable mode. The identity and the model are unchanged. `Function` needed no constructor, since its private digests are already visible inside the crate.

Proof: `pnpm run checks` passed with 79 nextest cases, 11 of them in `baseline_store`, and Mara and zban validation reported no problems. The tests kill a writer at three sizes, limit its file size, race eight writers, and read and copy during replacements. Removing the lock, the load-back, the identity check, or the rename each failed a matching test.

No formal model. The lock makes the comparison and the rename one step for other writers, and a reader sees only the rename. ADR-PUBLISH-RENAME names what would reopen that decision.

Ruled out:

- A transaction in the published file. It needs a journal beside the file, and a copy could miss it.
- A lock on the baseline itself. The rename replaces the locked file.
- One fixed name for the temporary file. If `cargo clean` removes the lock file, two writers could share it and publish a half-written database.
- Replacing a file of another format or a damaged one. It has no identity to start from, and it can belong to another program.

Requirements stay in Draft until collection and the commands use the store. A baseline that no ignore rule covers counts as an input. rpl-9159me tracks that.

Mara IDs: ADR-PUBLISH-RENAME, ADR-BASELINE-VALUE, ADR-EVIDENCE-IDENTITY, ADR-BASELINE, REQ-PATH-BASE, REQ-PUBLISH-BASELINE, REQ-BASELINE-IDENTITY, REQ-READ-ONLY, REQ-FORMAT-VERSIONS.
