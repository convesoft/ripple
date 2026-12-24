---
title: Select tests by whole file after the first release
status: draft
type: feature
priority: deferred
tags:
  - deferred
blocked_by:
  - rpl-9ybw0t
discovered_from: rpl-2p5mw3
created_at: 2026-12-24T21:49:14Z
---

Proposal 13 would let a developer name files instead of asking Ripple to find changes. Whole-file coverage can select more tests than a single edit within the file.

See [ADR-CANDIDATES](../docs/product.mara.md), [ADR-SEPARATE-SELECTION](../docs/interface.mara.md).

- [ ] Use `--files` with `select` and `run`. Match any named file, including shared helpers and tests declared in other files.
- [ ] Check a new or unmapped file, a copied baseline, and explicit test filters. Explain any widening.
