---
title: Explain which tests a workspace change affects
status: done
type: feature
parent: rpl-9ybw0t
blocked_by:
  - rpl-3qapr0
  - rpl-1sar4z
  - rpl-q4gfrw
created_at: 2026-12-24T21:48:51Z
closed_at: 2026-12-25T14:22:24Z
---

A caller needs to distinguish an empty selection, a valid selection of every eligible test, and insufficient evidence. Use the same plan for programmatic callers and local runs.

See [ADR-SEPARATE-SELECTION, REQ-SELECTION-REPORT](../docs/interface.mara.md), [REQ-TEST-SCOPE, REQ-ITEM-CHANGES, REQ-UNCERTAIN-CHANGES](../docs/selection.mara.md), [REQ-READ-ONLY](../docs/baseline.mara.md).

- [x] Combine item changes, path rules, new tests, and known gaps within the requested suite. Run `cargo ripple select --json` without executing tests or modifying the baseline.
- [x] Check separate CLI commands in one executable, a shared helper, and a change to an indirect input. Trace each decision to paths, executables, and test identities.
- [x] Exercise a missing or incompatible snapshot, ambiguous item identity, and a macro change. Verify the fallback reason and distinguish exit statuses 0 and 4.

- [x] Reproduce [RISK-STALE-INVENTORY](../docs/background.mara.md). Collect two crates, then delete or rename one integration test binary. Before refreshing, run the group with nextest. Omit the stale binary ID, include new cases after a rename, and retain every other selected case.

The rule for what a change selects is `rpl-q4gfrw`. This issue adds the command on top of it: find a usable baseline as `status` does, compare the inputs, and print the report of [ADR-SELECT-REPORT](../docs/interface.mara.md). Read the baseline and compare the inputs before any build, so a full-suite answer costs none. Share the function that decides with `run` and `collect --diff`.

## Summary of Changes

- `cargo ripple select [--baseline <path>] [--json] [-- <nextest args>]` prints the report `select`, version 1. `capabilities` lists both.
- `decision::decide` finds the baseline, compares the inputs, and returns the tests, the cause for the full suite, or an error. It hands the decision to a closure, because the decision borrows from the baseline. `run` and `collect --diff` can call it.
- `baseline/fit.rs` holds the check for a usable baseline. `status` and `decide` share it.
- `selection::select` keeps the effects of the changed paths if the listing fails, so an error after the comparison still reports `changes`.
- The items stay in their current status. `tests/selection_report.rs` verifies them end to end.

Proof: `pnpm run checks`.

How the contract was read where it leaves room:

- `baseline` is present whenever the place of the file is known, also for `missing-baseline`, `other-format`, and an unreadable file. `identity` is present only if a baseline was read.
- An incompatible baseline has no `changes`, because the comparison of the paths needs an equal context.
- `causes`, `packages`, and `programs` are always present and can be empty.
- `rule` is the TOML path of the rule, such as `workspace.metadata.ripple.rule[0]`.
- A missing lockfile makes the baseline incompatible, so `select` answers before Cargo could write one.

Ruled out:

- Reading only the header first. A second read for the evidence could find another baseline.
- A decision that owns its content. It would copy every name and path that the evidence already holds.

Limit: `select` compares the inputs before the build and not again after it. An edit during the build can go unnoticed until the next `select`.
