---
title: Execute plans that exceed the argument limit of Linux
status: todo
type: bug
priority: high
parent: rpl-9ybw0t
discovered_from: rpl-nwp9nj
created_at: 2026-12-25T15:05:21Z
---

A large plan cannot start. `TestPlan::run_command` passes every planned identity to nextest in `-E` options. It keeps each option below the limit for one argument, but Linux also limits all arguments and the environment together.

See [ADR-EXACT-EXECUTION, ADR-TWO-INVENTORIES](../docs/collection.mara.md), [ADR-RUN-REPORT](../docs/interface.mara.md).

## Reproduction

1. Create a package with a `harness = false` test that answers `--list` with 22,000 names of 90 characters each.
2. Run `cargo ripple run --json`. It exits with status 1 and the reason `cannot run nextest: Argument list too long (os error 7)`. No test runs, and `missing` names the whole plan. With a baseline, `select` names all of the tests for the same inputs.
3. Commit the project and run `cargo ripple collect --full --json`. It exits with status 1, `run-failed`, and the same system error.

`collect --full` on `origin/main` (180e0b2) has the same gap. Step 3 was run with a build of the branch of PR 30. For `origin/main` itself this is inferred from the code: `collect_for` there also starts `plan.run_command()`, which PR 30 does not change.

## Tasks

- [ ] Pass a plan of any size to nextest as one exact restriction, without widening it under a named profile.
- [ ] Test `run` and `collect --full` with a plan above the total limit.
- [ ] Remove the limit from ADR-RUN-REPORT.
