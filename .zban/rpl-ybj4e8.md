---
title: Investigate coverage from forcibly terminated children
status: draft
type: task
priority: deferred
tags:
  - deferred
discovered_from: rpl-2p5mw3
created_at: 2026-12-24T21:49:14Z
---

Proposal 5 would use continuous LLVM profiles to keep coverage when a child dies before flushing. Mara still needs explicit rules until the evidence justifies a change.

See [ADR-CANDIDATES](../docs/product.mara.md), [RISK-LOST-CHILD](../docs/collection.mara.md).

- [ ] Compare normal and continuous profiles for a controlled interruption on Linux x86-64 and ARM64.
- [ ] Check attribution and completeness against a normal exit. Report the cost and which cases still need rules.
