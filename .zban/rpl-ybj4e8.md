---
title: Investigate coverage from forcibly terminated children
status: draft
type: task
priority: deferred
tags:
  - deferred
blocked_by:
  - rpl-v91569
discovered_from: rpl-2p5mw3
created_at: 2026-12-24T21:49:14Z
---

Proposal 5 would use continuous LLVM profiles to keep coverage when a child dies before flushing. Mara still needs explicit rules until the evidence justifies a change.

See [ADR-CANDIDATES](../docs/product.mara.md), [RISK-LOST-CHILD](../docs/collection.mara.md).

- [ ] Compare normal and continuous profiles for a controlled interruption on Linux x86-64 and ARM64.
- [ ] Check attribution and completeness against a normal exit. Report the cost and which cases still need rules.

## Added on 2026-12-25

The maintainer said on 2026-12-25, in a Mara thread, that Mara's signal tests are to be fixed in Ripple. This issue is still a deferred draft. rpl-v91569 puts its priority to the maintainer. Nobody changed the priority, status, or tags here.

rpl-63hwft checks whether a Vitest worker that loads a `cdylib` in Node exits normally and writes a profile. If it is killed first, add that worker as a case to compare here.
