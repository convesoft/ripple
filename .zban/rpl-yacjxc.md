---
title: Decide whether path rules need full glob patterns
status: todo
type: task
priority: deferred
discovered_from: rpl-1sar4z
created_at: 2026-12-25T11:02:33Z
---

Path rules use a small syntax ([REQ-INPUT-RULES](../docs/selection.mara.md), [ADR-CARGO-METADATA](../docs/interface.mara.md)): `*` matches any run of characters including `/`, `**` as a whole component matches any number of components, every other character is literal, and `?`, brackets, braces, and backslashes are rejected. The maintainer accepted it on 2026-12-25 as the starting point.

Two review rounds on full glob semantics (the `globset` crate, then a hand-written matcher) each found wrong matches, which is why the small syntax replaced them.

- [ ] Collect rules from Mara and other users that the small syntax cannot express.
- [ ] If there are none, close this issue and record that in REQ-INPUT-RULES.
- [ ] Otherwise propose the smallest extension that covers them, with a configuration version change if an existing pattern would match differently.
