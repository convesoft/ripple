---
title: Replace cargo-affected in Mara and nx-rust on Linux
status: todo
type: epic
discovered_from: rpl-2p5mw3
created_at: 2026-12-24T21:47:30Z
---

Mara can use Ripple for local worktrees and CI on Linux x86-64 and ARM64. nx-rust can select tests without a custom compiler wrapper, database queries, or diagnostic matching.

Build the command, source comparison, test discovery, and baseline support independently. Use the resulting coverage to select and run tests, then refresh it incrementally. Verify the packaged Node API with both consumers before switching.

See [ADR-FIRST-RELEASE](../docs/index.mara.md), [ADR-CANDIDATES, GOAL-FOCUSED-TESTS, GOAL-TRUST, GOAL-INTEGRATION](../docs/product.mara.md), [ADR-INDEPENDENT-IMPLEMENTATION](../docs/decisions.mara.md), [REQ-PLATFORMS](../docs/interface.mara.md).

- [ ] Collect and reuse a portable baseline on each supported architecture.
- [ ] Show that CLI and Node callers agree on selection, fallback, and collection outcomes.
- [ ] Confirm that Mara and nx-rust can replace the pinned collector. Keep publishing and changes to other repositories separate.
