---
title: Keep a stored baseline of every released format and test that a later Ripple handles it
status: todo
type: task
priority: low
tags:
  - deferred
parent: rpl-9ybw0t
discovered_from: rpl-4j4zz0
created_at: 2026-12-26T11:13:31Z
---

Tests imitate another database format by setting `user_version` on a new file. No test opens a file that an older release wrote.

Start at the first release, since the format still changes before it.

See [REQ-FORMAT-VERSIONS](../docs/interface.mara.md) and REQ-READ-ONLY (`pnpm mara get REQ-READ-ONLY`).

- [ ] At each release that changes the format, commit one baseline written by that release.
- [ ] Test that the current Ripple refuses or reads each such file as documented, and leaves it unchanged.
