---
title: Find changes to Rust items with or without Git
status: todo
type: feature
parent: rpl-9ybw0t
created_at: 2026-12-24T21:48:06Z
---

Compare a source snapshot with the working tree. A new line above a function can shift its coverage ranges without changing the function. Identical method bodies can also belong to different types.

See [ADR-ITEM-HASHES, ADR-OPTIONAL-GIT, REQ-ITEM-CHANGES, REQ-WORKSPACE-CHANGES, REQ-UNCERTAIN-CHANGES](../docs/selection.mara.md), [REQ-PATH-BASE](../docs/baseline.mara.md).

- [ ] Match functions and methods by identity. Compare normalized hashes and report changed, removed, new, and ambiguous items.
- [ ] Exercise signature, attribute, and body changes, a moved function, a comment, duplicate bodies, a macro, and a position-sensitive input.
- [ ] Check staged, unstaged, untracked, renamed, and deleted inputs in a nested workspace. Compare with a copied tree without Git and a shallow checkout without the original revision.
