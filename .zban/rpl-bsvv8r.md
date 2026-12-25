---
title: Report a flaky failure that the JUnit report shows as passed
status: todo
type: bug
parent: rpl-9ybw0t
discovered_from: rpl-a2tk9x
created_at: 2026-12-25T19:16:32Z
---

With `flaky-result = "fail"`, nextest fails a test that passes only on a retry. `junit.flaky-fail-status = "success"` makes the JUnit report show that test as passed. Ripple takes each result from the report (`src/collection/report.rs`), so it does not name the test as failed. `run` also gives the wrong outcome. `main` at 441ab7c reads the report the same way.

Reproduction with nextest 0.9.152, in a package with this configuration, a test `flaky` that fails if `NEXTEST_ATTEMPT` is `1`, and a test `steady` that always passes:

```toml
[profile.default]
retries = 1
flaky-result = "fail"

[profile.default.junit]
flaky-fail-status = "success"
```

Outcome and exit status of each command, for both values of `flaky-fail-status`:

| Command | `"failure"` | `"success"` |
| --- | --- | --- |
| `run`, full suite or selection | `tests-failed` (3), names `flaky` | `error` (1): "it reported that every planned test passed" |
| `collect --full` or `--diff`, every planned test ran | `tests-failed` (3), names `flaky` | `tests-failed` (3), but `failed` is empty |
| `collect --full -- --test-threads 1`, nextest cancels `steady` after the failure | `tests-failed` (3), names `flaky` | `refused` (2), names only `steady` as missing |

No case publishes a baseline.

`flaky-fail-status` stays part of the context input `nextest-profile`, because it changes these outcomes.

See [ADR-RUN-EVIDENCE](../docs/collection.mara.md), [ADR-RUN-REPORT, REQ-EXIT-STATUS](../docs/interface.mara.md).

- [ ] Report `tests-failed` and name the test for every command, whatever the value of `flaky-fail-status`.
