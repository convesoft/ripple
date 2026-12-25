---
title: Keep a baseline usable when only the JUnit destination differs
status: todo
type: bug
priority: high
parent: rpl-9ybw0t
discovered_from: rpl-4j4zz0
created_at: 2026-12-25T17:36:46Z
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

- [ ] Leave the settings of the JUnit report out of the context, for the repository's configuration and for tool configurations.
- [ ] Run a selection through `run()` with a report path of the caller, and check that the report holds exactly the selected tests.
