---
title: Assess file tracing for inputs outside Rust coverage
status: draft
type: task
priority: deferred
tags:
  - deferred
discovered_from: rpl-2p5mw3
created_at: 2026-12-24T21:49:14Z
---

Proposal 11 could identify tests that read a fixture. A browser or Node test may open only a compiled artifact, while the change affects the source that produced it.

See [ADR-CANDIDATES](../docs/product.mara.md), [RISK-INDIRECT-INPUTS](../docs/selection.mara.md).

- [ ] Compare direct fixture reads with loads of a built addon or WebAssembly module in a disposable project.
- [ ] Identify which source changes a trace can explain. Report the cost, platform limits, and rules still needed.
