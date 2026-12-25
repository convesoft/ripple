---
title: Remove partial baseline files left by a killed writer
status: done
type: feature
discovered_from: rpl-2qz9cf
created_at: 2026-12-25T11:02:42Z
closed_at: 2026-12-25T13:30:11Z
---

Publishing writes the baseline to a `.partial-*` file beside the target and renames it ([ADR-PUBLISH-RENAME](../docs/baseline.mara.md)). A writer that is killed leaves that file behind, and nothing removes it. The maintainer suggested on 2026-12-25 that the next run clean it up.

A partial file can also belong to a writer that is still running, so the cleanup must tell the two apart before deleting anything.

- [x] Choose how to recognise an abandoned partial file, for example an advisory lock that the writer holds on it. Record the choice in ADR-PUBLISH-RENAME. Age alone can delete the file of a slow writer.
- [x] Remove abandoned partial files at the start of a publish. Never remove one during `status`, which must not write ([REQ-READ-ONLY](../docs/baseline.mara.md)).
- [x] Test a killed writer followed by a publish, and two concurrent writers. The published baseline must be intact in both.

## Summary of Changes

`publish` in `crates/cargo-ripple/src/baseline/store.rs` removes the temporary files of killed writers. It does so under the existing lock, after the comparison and before it creates its own file. Every writer takes the lock before it creates its file and holds it until the rename, so no file found there belongs to a running writer.

A file must also have the name of this baseline's temporary files and be empty or carry Ripple's application ID. The random part of the name grew from 6 to 16 characters, so a name such as `.partial-backup` never matches. A failed removal prints a warning to standard error and the publication goes on.

Files that an earlier build left have the short name. They stay until someone deletes them.

Proof: `pnpm run checks`. The store tests kill a writer at three sizes and publish afterwards, leave files as a dead writer would, and start a second writer while the first one writes. Cleaning up before taking the lock, skipping the content check, and accepting any random part each failed a store test.

Ruled out:

- Age. A slow writer's file can be old.
- A lock on each temporary file. The lock on the baseline already proves the same.
- The name alone. A user's file can match it.
- Recording the name in the lock file. That adds a persisted format and loses the name after a power failure.

Mara IDs: ADR-PUBLISH-RENAME, REQ-PUBLISH-BASELINE, REQ-READ-ONLY.
