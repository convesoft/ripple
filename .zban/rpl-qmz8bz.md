---
title: Count the executable bit of a declared runtime file as part of its input
status: todo
type: bug
tags:
  - maintainer
discovered_from: rpl-q4gfrw
created_at: 2026-12-25T13:52:30Z
---

The context records a declared `runtime` file such as `tools/schema` by its content alone. The workspace snapshot also records its executable bit. If only the bit changes, the context stays equal, so by [ADR-CHANGE-EFFECTS](../docs/selection.mara.md) the path is `harmless` and selects no test. A test that starts the program can fail now.

This changes the value of a context input, so it needs the maintainer's approval with ADR-DECLARED-INPUTS.

- [ ] Decide whether `runtime:<name>` covers the executable bit of a file inside the reported root.
- [ ] Test that removing the bit no longer yields an empty selection.
