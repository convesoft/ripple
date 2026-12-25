---
title: Keep a baseline out of the inputs it describes
status: todo
type: bug
parent: rpl-9ybw0t
discovered_from: rpl-2qz9cf
created_at: 2026-12-25T10:28:23Z
---

Without Git, `WorkspaceSnapshot::capture` leaves out `target/` only if an ignore rule covers it or it holds a `CACHEDIR.TAG`. Copy a baseline into a fresh tree that has neither, and `target/ripple/baseline.sqlite` becomes an added input. An added input that Ripple cannot attribute can select more tests than the change needs. The same happens in Git if no rule ignores the file, for example with `--baseline` pointing into the checkout.

See [REQ-WORKSPACE-CHANGES](../docs/selection.mara.md) and [ADR-BASELINE-VALUE](../docs/baseline.mara.md).

- [ ] Leave the baseline in use, its `.lock` file, and its `.partial-` files out of the snapshot.
- [ ] Copy a baseline into a tree without Git, ignore rules, or build output. Verify that no input changed.
