---
title: Share Rust identities across source analysis, nextest, and collection
status: done
type: task
parent: rpl-9ybw0t
related:
  - rpl-nwdd6v
  - rpl-v11pe5
  - rpl-wy2n1n
  - rpl-whh4z2
created_at: 2026-12-24T22:00:58Z
closed_at: 2026-12-24T22:06:13Z
---

Give the three parallel implementations a common vocabulary in the cargo-ripple library. Coverage must join tests and builds to the same Rust items even when a test name repeats or an executable moves.

See [ADR-WORKSPACE and ADR-SHARED-IDENTITIES](../../docs/decisions.mara.md), [ADR-ITEM-HASHES and REQ-TEST-SCOPE](../../docs/selection.mara.md), [REQ-PATH-BASE](../../docs/baseline.mara.md), and [REQ-ATTRIBUTION](../../docs/collection.mara.md).

- [x] Separate source item identity from the observed content hash and location.
- [x] Identify a test by package, nextest binary ID, and test name. Distinguish test binaries from executables that tests can start.
- [x] Exercise the shared types across modules. Check repeated names, moved paths, and edits without changing the CLI or choosing a storage format.

## Summary of Changes

Added the Rust library target to the existing Cargo package. The items, nextest, and build modules share keys by value. A shared registry would require discovery and collection to agree on insertion order. Keeping spans, hashes, and local paths outside the keys lets a caller compare independent observations.

[ADR-SHARED-IDENTITIES](../../docs/decisions.mara.md) records the choice under ADR-WORKSPACE. The types support ADR-ITEM-HASHES and REQ-TEST-SCOPE. REQ-ITEM-CHANGES, REQ-PATH-BASE, and REQ-ATTRIBUTION still need their producers and end-to-end checks.

The new integration tests first failed to import the missing library. With the library in place, `pnpm run checks` passed all six cases, formatting, Clippy, and project validation. `pnpm run check:assumptions` passed. Mara matched all cases and passed the tests-passed gate for ADR-SHARED-IDENTITIES. Both revision comparisons completed without losses.
