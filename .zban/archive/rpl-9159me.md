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

`BaselineFiles` in `baseline/store.rs` owns the names that belong to a baseline: the file, `.lock`, the SQLite side files, and the exact temporary names that the store generates. It compares paths as text and follows no link. The check for `conflicting-report` still follows links. `WorkspaceSnapshot::capture` takes it and leaves these files out, with or without Git and even if Git tracks them. `collect` also ignores them when it checks that the checkout is clean. Otherwise a second collection with `--baseline` inside the checkout would be refused.

A baseline stored before this fix can list such a path. `capture` records each listed or known path that it left out in `baseline_files`, and `changes_to` skips those paths. The database and the reports are unchanged.

Limits:

- Ripple recognizes only the baseline in use. An old baseline that lists itself and is then read from another path below the root still reports the old path as removed.
- A symbolic or hard link that leads to the baseline is an input. If `--baseline` names the file through a link, the file that the link names is left out and the link itself is an input.
- `Cargo.toml` and `Cargo.lock` always count. With `--baseline Cargo`, Ripple still locks `Cargo.lock`, but no longer leaves it out.
- A baseline that Git tracks inside a submodule still marks the submodule as changed for the clean check.

Ruled out:

- Filtering the inputs when a baseline is loaded: its identity covers them, so the check against the stored identity would fail.
- Following links, or matching the bare `.partial-` prefix: the first version did both. A review showed that it hid the target of a side-file link, an input replaced by a link to the lock file, and ordinary files with a similar name.

Proof: `NX_DAEMON=false NX_USE_LOCAL=true pnpm run checks` passed with 196 cases. `a_baseline_inside_the_tree_is_not_an_input` and `a_baseline_inside_the_checkout_does_not_make_it_dirty` fail when `BaselineFiles::contains` always returns false. `a_file_beside_the_baseline_still_makes_a_checkout_dirty`, `an_input_that_becomes_a_link_to_a_baseline_file_is_a_change`, and `a_path_that_only_resembles_or_reaches_the_baseline_is_an_input` fail with the first version.
