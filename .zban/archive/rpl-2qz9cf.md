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

`crates/cargo-ripple/src/baseline/store.rs` has `read_header`, `load`, and `publish`. `baseline/store/tables.rs` holds the SQL. A writer locks `<baseline>.lock`, loads the current baseline and compares its identity, writes and loads back a temporary file, flushes it, and renames it over the baseline. Readers use SQLite's immutable mode. The identity and the model are unchanged. `Function` needed no constructor, since its private digests are already visible inside the crate.

Proof: `pnpm run checks` passed with 79 nextest cases, 11 of them in `baseline_store`, and Mara and zban validation reported no problems. The tests kill a writer at three sizes, limit its file size, race eight writers, and read and copy during replacements. Removing the lock, the load-back, the identity check, or the rename each failed a matching test.

No formal model. The lock makes the comparison and the rename one step for other writers, and a reader sees only the rename. ADR-PUBLISH-RENAME names what would reopen that decision.

Ruled out:

- A transaction in the published file. It needs a journal beside the file, and a copy could miss it.
- A lock on the baseline itself. The rename replaces the locked file.
- One fixed name for the temporary file. If `cargo clean` removes the lock file, two writers could share it and publish a half-written database.
- Replacing a file of another format or a damaged one. It has no identity to start from, and it can belong to another program.

Requirements stay in Draft until collection and the commands use the store. A baseline that no ignore rule covers counts as an input. rpl-9159me tracks that.

Mara IDs: ADR-PUBLISH-RENAME, ADR-BASELINE-VALUE, ADR-EVIDENCE-IDENTITY, ADR-BASELINE, REQ-PATH-BASE, REQ-PUBLISH-BASELINE, REQ-BASELINE-IDENTITY, REQ-READ-ONLY, REQ-FORMAT-VERSIONS.

## Review fixes

Two reviews of PR 13 found cases where a write could harm another file or a reader could trust the wrong state.

- A writer removes only its own temporary file. A killed writer's file now stays until someone deletes it.
- `publish` loads the whole current baseline under the lock, so it refuses to replace a damaged one.
- A dangling link stays, and the first publication creates its target.
- `Gaps` cannot be empty, so incomplete or missing coverage always names a gap. Loading rejects a header that disagrees with the tests. Identities are unchanged.
- An access failure in SQLite is an `Io` error and no longer counts as damage.
- Reading and publishing refuse a baseline that has a `-wal` or `-journal` file with content beside it.
- The readers in the replacement test stop when a publication panics.

Proof: each new store test failed before its fix. An injected panic made the reader test hang without its guard and fail at once with it. `pnpm run checks` passed.

Ruled out:

- Letting SQLite read the write-ahead log. It needs a `-shm` file, and rolling back a journal changes the database.
- Deleting leftovers by name. A user's file can match the pattern.
