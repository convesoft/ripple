---
title: Remove partial baseline files left by a killed writer
status: done
type: feature
discovered_from: rpl-2qz9cf
created_at: 2026-12-25T11:02:42Z
closed_at: 2026-12-25T13:30:11Z
---

Publishing wrote the baseline to a `.partial-*` file beside the target and renamed it ([ADR-PUBLISH-RENAME](../docs/baseline.mara.md)). A writer that was killed left that file behind, and nothing removed it. The maintainer suggested on 2026-12-25 that the next run clean it up.

A partial file can also belong to a writer that is still running, so the cleanup must tell the two apart before deleting anything.

- [x] Choose how to recognise an abandoned partial file, for example an advisory lock that the writer holds on it. Record the choice in ADR-PUBLISH-RENAME. Age alone can delete the file of a slow writer.
- [x] Remove abandoned partial files at the start of a publish. Never remove one during `status`, which must not write ([REQ-READ-ONLY](../docs/baseline.mara.md)).
- [x] Test a killed writer followed by a publish, and two concurrent writers. The published baseline must be intact in both.

## Summary of Changes

`publish` in `crates/cargo-ripple/src/baseline/store.rs` writes to one fixed name, `.<baseline>.partial`. The writer that holds the lock and passed the comparison removes what is at that name without following a link, then creates its own file exclusively. It lists no directory and removes no other name.

- Before it writes and again before the rename, the writer checks by device and inode that the name still leads to its file. If not, it fails and leaves the baseline and the other file alone.
- A lock file that is a symbolic link is refused.
- A `-wal` or `-journal` file with content beside the temporary name is refused. SQLite would delete it.
- `conflicting-report` also covers the temporary name.

Files that earlier builds left under random names stay until someone deletes them.

Proof: `pnpm run checks` passed. Undoing each of these protections in turn failed a test, except the check before writing, which no test covers.

Ruled out:

- A search for random names, with or without a content check. An independent review showed that it deleted a separate baseline and an empty user file with matching names, and that a file could change between the check and the removal.
- Age. A slow writer's file can be old.
- A lock on each temporary file. The lock on the baseline already proves the same.
- Recording the name in the lock file. That adds a persisted format and loses the name after a power failure.

Mara IDs: ADR-PUBLISH-RENAME, ADR-COLLECT-REPORT, REQ-PUBLISH-BASELINE, REQ-READ-ONLY.
