---
title: Remove partial baseline files left by a killed writer
status: todo
type: feature
discovered_from: rpl-2qz9cf
created_at: 2026-12-25T11:02:42Z
---

Publishing writes the baseline to a `.partial-*` file beside the target and renames it ([ADR-PUBLISH-RENAME](../docs/baseline.mara.md)). A writer that is killed leaves that file behind, and nothing removes it. The maintainer suggested on 2026-12-25 that the next run clean it up.

A partial file can also belong to a writer that is still running, so the cleanup must tell the two apart before deleting anything.

- [ ] Choose how to recognise an abandoned partial file, for example an advisory lock that the writer holds on it. Record the choice in ADR-PUBLISH-RENAME. Age alone can delete the file of a slow writer.
- [ ] Remove abandoned partial files at the start of a publish. Never remove one during `status`, which must not write ([REQ-READ-ONLY](../docs/baseline.mara.md)).
- [ ] Test a killed writer followed by a publish, and two concurrent writers. The published baseline must be intact in both.
