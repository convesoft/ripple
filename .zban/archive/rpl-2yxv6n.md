---
title: Name a compiler wrapper outside the checkout by its file name
status: done
type: task
discovered_from: rpl-7dn1w8
created_at: 2026-12-25T12:13:01Z
closed_at: 2026-12-25T12:13:55Z
---

A CI that sets `RUSTC_WRAPPER=/path/to/sccache` produces baselines that a laptop with the wrapper elsewhere reports as `incompatible`, which defeats copying a baseline. The maintainer decided on 2026-12-25 that a wrapper outside the reported root counts by its file name only, and approved ADR-STATUS-STATES and ADR-DECLARED-INPUTS.

See [ADR-CONTEXT-INPUTS, REQ-CONTEXT](../docs/baseline.mara.md), [ADR-STATUS-STATES, ADR-DECLARED-INPUTS](../docs/interface.mara.md).

- [x] Record the file name of a wrapper whose absolute path is outside the reported root. Keep the place of a wrapper inside the root.
- [x] Show that the same wrapper in two places agrees, and that another wrapper or one inside the root at another place differs.
- [x] Mark ADR-STATUS-STATES and ADR-DECLARED-INPUTS as Accepted.

## Summary of Changes

`Context::current` replaces the value of `RUSTC_WRAPPER`, `RUSTC_WORKSPACE_WRAPPER`, and their `build.*` settings with the file name when the path is absolute and outside the reported root. ADR-CONTEXT-INPUTS states the rule and its cost: two programs of one name outside the root look equal. ADR-STATUS-STATES and ADR-DECLARED-INPUTS are Accepted with the maintainer's approval.

Proof: `NX_DAEMON=false NX_USE_LOCAL=true pnpm run checks` passed with 163 cases. `a_wrapper_outside_the_checkout_counts_by_its_file_name` fails against the previous production code.

Ruled out: ignoring wrappers unless declared, since an undeclared wrapper that adds flags would go unnoticed. Linkers and `RUSTC` keep their full paths, since the decision covers wrappers only.
