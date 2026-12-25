---
title: Execute plans that exceed the argument limit of Linux
status: done
type: bug
priority: high
parent: rpl-9ybw0t
discovered_from: rpl-nwp9nj
created_at: 2026-12-25T15:05:21Z
closed_at: 2026-12-25T16:08:13Z
---

A large plan cannot start. `TestPlan::run_command` passes every planned identity to nextest in `-E` options. It keeps each option below the limit for one argument, but Linux also limits all arguments and the environment together.

See [ADR-EXACT-EXECUTION, ADR-TWO-INVENTORIES](../docs/collection.mara.md), [ADR-RUN-REPORT](../docs/interface.mara.md).

## Reproduction

1. Create a package with a `harness = false` test that answers `--list` with 22,000 names of 90 characters each.
2. Run `cargo ripple run --json`. It exits with status 1 and the reason `cannot run nextest: Argument list too long (os error 7)`. No test runs, and `missing` names the whole plan. With a baseline, `select` names all of the tests for the same inputs.
3. Commit the project and run `cargo ripple collect --full --json`. It exits with status 1, `run-failed`, and the same system error.

`collect --full` on `origin/main` (180e0b2) has the same gap. Step 3 was run with a build of the branch of PR 30. For `origin/main` itself this is inferred from the code: `collect_for` there also starts `plan.run_command()`, which PR 30 does not change.

## Tasks

- [x] Pass a plan of any size to nextest as one exact restriction, without widening it under a named profile.
- [x] Test `run` and `collect --full` with a plan above the total limit.
- [x] Remove the limit from ADR-RUN-REPORT.

## Summary of Changes

A plan above 100 KiB now reaches nextest through a file. Ripple copies the user's configuration file to its private directory, puts the plan first in the overrides of the active profile as the `default-filter` for every platform, and passes the copy with `--config-file`. A smaller plan still uses `-E`, one option for each binary. Both forms nest the expression in halves. `collect --full`, `collect --diff`, and `run` share this path.

`TestSuite::matching` passes only the filterset of one rule and no test names, so it needed no change.

Mara items: ADR-EXACT-EXECUTION, ADR-TWO-INVENTORIES, REQ-EXECUTED-SET, REQ-RUN-PLAN, ADR-RUN-REPORT.

### Proof

- `cargo nextest run -p cargo-ripple --test run_command above_the_argument_limit`: both tests failed before the fix with `Argument list too long (os error 7)`, one in `run` and one in `collect --full`. Both pass now.
- `pnpm run checks`: 267 of 267 tests passed, before a rebase onto a commit that changes only docs. The assumption checks passed again after it.
- The reproduction above with 22,000 tests: `run` executed 22,000 with none missing or unexpected (22 s), and `collect --full` stored 22,000 (62 s).

### Ruled out

- Nextest 0.9.152 reads no filterset or test list from standard input or a file, except in its configuration.
- Naming a whole binary shortens only a full suite, and it runs tests added after the listing.
- Several nextest runs would each apply `--max-fail` and setup scripts, and write separate reports.
- A tool configuration has a lower priority than the user's file, so a platform override there would win.
- A flat expression of 100,000 names overflows nextest's stack. The nested one does not.

### Limits

- Nextest compares each test with each planned name. In a trial, 200,000 tests with 100,000 planned names did not finish listing in 100 s.
- With `--ignore-default-filter`, `default()` in the user's own overrides stands for a large plan. ADR-TWO-INVENTORIES records this.
