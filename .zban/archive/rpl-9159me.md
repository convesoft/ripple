---
title: Keep a baseline out of the inputs it describes
status: done
type: bug
parent: rpl-9ybw0t
discovered_from: rpl-2qz9cf
created_at: 2026-12-25T10:28:23Z
closed_at: 2026-12-25T13:29:41Z
---

Without Git, `WorkspaceSnapshot::capture` leaves out `target/` only if an ignore rule covers it or it holds a `CACHEDIR.TAG`. Copy a baseline into a fresh tree that has neither, and `target/ripple/baseline.sqlite` becomes an added input. An added input that Ripple cannot attribute can select more tests than the change needs. The same happens in Git if no rule ignores the file, for example with `--baseline` pointing into the checkout.

See [REQ-WORKSPACE-CHANGES](../docs/selection.mara.md) and [ADR-BASELINE-VALUE](../docs/baseline.mara.md).

- [x] Leave the baseline in use, its `.lock` file, and its `.partial-` files out of the snapshot.
- [x] Copy a baseline into a tree without Git, ignore rules, or build output. Verify that no input changed.

## Summary of Changes

`BaselineFiles` in `baseline/store.rs` owns the names that belong to a baseline: the file, `.lock`, the SQLite side files, `.partial-*`, and every link that leads to one of them. The check for `conflicting-report` uses the same list of files. `WorkspaceSnapshot::capture` takes it and leaves these files out, with or without Git and even if Git tracks them. `collect` also ignores them when it checks that the checkout is clean. Otherwise a second collection with `--baseline` inside the checkout would be refused.

A baseline stored before this fix can list such a path. `capture` records each listed or known path that it left out in `baseline_files`, and `changes_to` skips those paths. The database and the reports are unchanged.

Limits:

- Ripple recognizes only the baseline in use. An old baseline that lists itself and is then read from another path below the root still reports the old path as removed.
- A baseline that Git tracks inside a submodule still marks the submodule as changed for the clean check.

Ruled out:

- Filtering the inputs when a baseline is loaded: its identity covers them, so the check against the stored identity would fail.
- Matching paths only by text: a link in the checkout has the content of the baseline and changes with it.

Proof: `NX_DAEMON=false NX_USE_LOCAL=true pnpm run checks` passed with 192 cases. `a_baseline_inside_the_tree_is_not_an_input` and `a_baseline_inside_the_checkout_does_not_make_it_dirty` fail when `BaselineFiles::contains` always returns false.
