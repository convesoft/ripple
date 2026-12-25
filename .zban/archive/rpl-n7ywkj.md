---
title: Leave Cargo's target directory out of the inputs without a cache mark
status: done
type: bug
parent: rpl-9ybw0t
discovered_from: rpl-ebp9en
created_at: 2026-12-25T14:28:13Z
closed_at: 2026-12-25T14:48:52Z
---

A snapshot leaves out `target/` only if an ignore rule covers it or it holds a `CACHEDIR.TAG`. Cargo and Ripple write that mark only when they create the directory. Restore just `target/ripple/baseline.sqlite` into a checkout without an ignore rule, and the directory exists without a mark. The first `select` builds there and answers. The second one reports every build output as an added input and selects more tests. A review of PR 26 reproduced this with 50 added paths. `collect` has the same gap.

See [REQ-WORKSPACE-CHANGES](../docs/selection.mara.md) and [ADR-COLLECTION-INPUTS](../docs/collection.mara.md).

- [x] Leave out the target directory that Cargo reports for the request, whether or not it has a mark. Keep the baseline files rule for a baseline stored elsewhere.
- [x] Restore only the baseline into a tree without ignore rules. Run `select` twice and verify the same answer and no added path.

## Summary of Changes

`Workspace::read` now keeps the target directory that `cargo metadata` reports and the one that `--target-dir` names. `select` and `collect` leave out untracked files below them, with or without a cache mark. This also covers the clean checkout test of `collect`. Tracked files and inputs of the stored baseline still count. Paths decide exactly: only the workspace root is canonicalized, and a directory that holds a package of the workspace is never left out.

Text changed, status kept: REQ-WORKSPACE-CHANGES, ADR-COLLECTION-INPUTS.

Proof: `cargo nextest run -p cargo-ripple -E 'test(build_outputs) + test(only_the_exact)'`. The two `build_outputs` tests failed before the fix, one with `unbounded-change` on the second `select`, the other with `not-stored`. All three pass now, and so does `pnpm run checks`.

Ruled out:

- Writing the missing mark into an existing directory. `select` would then write into a directory that it did not create, and `--target-dir src` would hide sources.
- Following a link at the target directory. It can lead to sources.
- Always leaving out `<workspace>/target`. That is a guess by name if the caller moves the directory.

Limit: if a request moves the target directory, an older unmarked `target/` counts as an input, since Cargo no longer names it.
