---
title: Report tests that nextest stopped as not finished instead of failed
status: todo
type: bug
priority: low
discovered_from: rpl-d7k4qh
created_at: 2026-12-29T21:40:05Z
---

With `cargo ripple run -- --max-fail=1:immediate`, nextest stops the running tests after the first failure. Ripple then names all of them in `failed`. In Mara's playground at step 90 with the fault `init-existing`, one test failed and nextest stopped 31. The report of Ripple listed 32 failed tests. With the default `--max-fail=1`, it listed the one.

`report.rs` in `collection` counts every `NonSuccess` case of nextest's JUnit report as failed. A stopped test has no verdict, so `missing` fits it better ([ADR-RUN-REPORT](../docs/interface.mara.md)). The real failure is hard to find in the long list.

- [ ] Find out whether the JUnit report tells a stopped test from one that a signal ended by itself, which has failed.
- [ ] Report the stopped tests as `missing`, with a test that uses `--max-fail=1:immediate`.

Evidence: `init-existing-immediate.json` and `.log` in `~/Work/local/experiments/2026-12-29-ripple-test-order/data`, with Ripple b69d31f and nextest 0.9.152.
