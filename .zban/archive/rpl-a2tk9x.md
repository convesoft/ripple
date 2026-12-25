---
title: Keep a baseline usable when only the JUnit destination differs
status: done
type: bug
priority: high
parent: rpl-9ybw0t
discovered_from: rpl-4j4zz0
created_at: 2026-12-25T17:36:46Z
closed_at: 2026-12-25T18:01:33Z
---

A setting that only says where nextest writes its JUnit report changes the input `nextest-profile`. The baseline is then incompatible and the full suite runs. Retries and the number of test threads in the same table keep it compatible.

nx-rust passes `--tool-config-file nx-rust:<temporary file>` with a new report path for each run, to split the report by crate. Through `run()` it would therefore never get a selection. A repository that adds `[profile.<name>.junit]` also loses its baseline once.

Reproduction with a usable baseline of any workspace:

```sh
printf '[profile.default.junit]\npath = "/some/where/junit.xml"\n' > ../tool.toml
cargo ripple status --json -- --tool-config-file runner:$PWD/../tool.toml
```

The state is `incompatible` and the reason names `nextest-profile`. With `retries = 2` in place of the table, it is `usable`. The same happens with the table in `.config/nextest.toml`.

A caller can avoid this today by using `selectSync` and running nextest itself, as `packages/ripple/tests/task-runner.test.ts` does.

See [ADR-CONTEXT-INPUTS, REQ-CONTEXT](../docs/baseline.mara.md), [ADR-RUN-EVIDENCE](../docs/collection.mara.md), [ADR-RUN-REPORT](../docs/interface.mara.md).

- [x] Leave the settings of the JUnit report out of the context, for the repository's configuration and for tool configurations.
- [x] Run a selection through `run()` with a report path of the caller, and check that the report holds exactly the selected tests.

## Summary of Changes

The input `nextest-profile` no longer holds the settings of nextest's JUnit report. `JUNIT_REPORT` in `src/baseline/current.rs` names all six keys that nextest 0.9.152 has under `junit`: `path`, `report-name`, `store-success-output`, `store-failure-output`, `report-skipped`, and `flaky-fail-status`. Ripple removes them from profiles, overrides, and setup scripts, in the repository's configuration and in tool configurations. An unknown key under `junit` and every setting beside it still count. ADR-CONTEXT-INPUTS states the rule.

Proof: `pnpm run checks` passes. Before the fix, these tests failed with the reason `nextest-profile`, and they pass now:

- `the_junit_report_is_no_input_but_everything_beside_it_is` in `tests/baseline_status.rs`
- `a_caller_can_choose_another_report_for_each_run` in `tests/run_command.rs`
- `each run can write its report to a path of its own` in `packages/ripple/tests/task-runner.test.ts`

A report over the baseline or in the place of a directory is still refused, now with a compatible baseline.

Ruled out:

- Removing the whole `junit` table would also ignore a key that a later nextest adds, whatever it does.
- Ignoring tool configurations would miss their filters, overrides, and scripts.
- Leaving out `store.dir` is not needed. It moves everything that nextest stores, not only the report.

Mara: ADR-CONTEXT-INPUTS, REQ-CONTEXT, REQ-RUN-PLAN, REQ-EXECUTED-SET, REQ-READ-ONLY, ADR-RUN-EVIDENCE, REQ-NODE-API.
