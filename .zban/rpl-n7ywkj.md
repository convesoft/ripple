---
title: Leave Cargo's target directory out of the inputs without a cache mark
status: todo
type: bug
parent: rpl-9ybw0t
discovered_from: rpl-ebp9en
created_at: 2026-12-25T14:28:13Z
---

A snapshot leaves out `target/` only if an ignore rule covers it or it holds a `CACHEDIR.TAG`. Cargo and Ripple write that mark only when they create the directory. Restore just `target/ripple/baseline.sqlite` into a checkout without an ignore rule, and the directory exists without a mark. The first `select` builds there and answers. The second one reports every build output as an added input and selects more tests. A review of PR 26 reproduced this with 50 added paths. `collect` has the same gap.

See [REQ-WORKSPACE-CHANGES](../docs/selection.mara.md) and [ADR-COLLECTION-INPUTS](../docs/collection.mara.md).

- [ ] Leave out the target directory that Cargo reports for the request, whether or not it has a mark. Keep the baseline files rule for a baseline stored elsewhere.
- [ ] Restore only the baseline into a tree without ignore rules. Run `select` twice and verify the same answer and no added path.
