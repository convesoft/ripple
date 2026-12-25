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

## Review Fixes

Two reviews of the first version found that a large plan could behave differently from a small one. The copy of the configuration stays, but Ripple now edits the user's text in place and names the profile.

- Under `MIRI_SYSROOT`, Ripple put the plan into the profile `default` while nextest used `default-miri`, so unplanned tests ran. Ripple now follows the same order as nextest and passes the profile with `--profile`, which nextest prefers to both environment variables.
- The copy sorted its tables, which reordered setup scripts. `toml_edit` now adds one override and leaves the rest of the file as it is.
- Other users could read the copy. Its directory now has mode 0700 for `run` as well as `collect`, and the file has mode 0600.
- One read of the configuration serves the copy and the check of the JUnit destination.
- `TestPlan::run_command` is the only builder. It can fail, computes the expressions once, and picks `-E` or the file itself.

### Proof

- With the new tests on the source of 445b8c4, three fail: `a_large_plan_restricts_the_profile_that_nextest_picks_under_miri` (other tests ran), `a_large_plan_keeps_the_order_of_setup_scripts` (`aconsume` ran first), and `only_the_owner_can_read_the_configuration_of_a_large_plan` (modes 755 and 644). All pass now.
- `a_collection_and_a_selection_above_the_argument_limit_run_exactly` now covers `collect --diff`. It also passes on 445b8c4.
- `the_override_comes_first_in_every_form_and_nothing_else_moves` covers the forms that TOML allows for the profile and its overrides.

### Ruled out, tried with nextest 0.9.152

- The plan in a tool configuration for the active profile: the user's override won, and all 3 tests ran instead of 1.
- A profile of Ripple's own that inherits from the active one, in a tool configuration: the plan was exact, but tests and setup scripts saw `NEXTEST_PROFILE=ripple`.
- The user's file as a tool configuration below Ripple's: nextest rejected it, since only the user's own file can enable experimental features such as setup scripts.
- Asking nextest for the active profile: neither `show-config` nor `list` reports it. Only tests and scripts see it.

### Limits

- No test edits the configuration between the check of the JUnit destination and the start. One value now serves both. Nextest still reads the user's file itself for a small plan, and tool configurations for any plan.
- No test shows the effect of `--profile` alone, since Ripple's own order agrees with nextest 0.9.152. It protects the plan if a later nextest picks another profile.

## Follow-up: values that look like options

The review of b3a89e9 found that a large run passed the profile as two arguments, `--profile` and `-ci`. Nextest read `-ci` as another option and exited with status 2, so `run` and `collect --full` ran nothing. Small plans worked.

Ripple now passes the profile as `--profile=<name>`. Manifest paths, target directories, and `--config` values had the same fault for plans of any size, and now also stay in the argument of their option.

Proof: two new tests of the built binary fail with the sources of b3a89e9 and pass now.

- `a_large_plan_runs_under_a_profile_that_looks_like_an_option` gives the profile `-ci` as an option and through `NEXTEST_PROFILE`, to `run` and `collect --full`.
- `paths_that_look_like_options_reach_every_command` covers `--manifest-path=-ws/Cargo.toml`, `--config=-cargo.toml`, and `--target-dir=-target`. On b3a89e9 it stops at the first of them.

## Merge with PR 35

The merge with 0a3f3a5 keeps both changes. The checks of the store, the report destination, and regular files now use the one configuration that Ripple also copies for a large plan. The free tool name comes from the same configuration.

Two new tests run `run` and `collect --full` with a large plan, since the tests of PR 35 use only small ones:

- `a_large_plan_keeps_the_report_away_from_the_baseline_and_from_pipes` covers a report and a store below a side file of the baseline, and a named pipe, once behind a missing directory. Without the baseline check right before the run, it fails, because `run` executes all 64 tests and creates a directory beside the baseline.
- `a_large_plan_keeps_a_tool_configuration_named_like_that_of_ripple` covers a tool that the caller names `ripple`.

Proof: `pnpm run checks` passed on the merged tree, 283 of 283 tests.
