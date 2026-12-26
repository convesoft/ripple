---
title: Let Mara read the results of the Node tests
status: todo
type: task
priority: low
parent: rpl-9ybw0t
discovered_from: rpl-4j4zz0
created_at: 2026-12-26T11:07:21Z
---

The Node tests in `packages/ripple/tests` write JUnit XML from `node --test` to `target/node-test/ripple.xml`. The pinned Mara has no reader for that report (`node_modules/@convesoft/mara/docs/results.mara.md` lists nextest, vitest, pytest, bats, apex, go-test, pg_prove and lspec). `mara results read` therefore covers only the nextest report.

Measured at 2839af5 with a full `pnpm run test`:

- `test-execution` shows 369 Rust tests as `pass` and all 29 Node tests as `unavailable`.
- `test-results` shows 38 links to Node tests as `unavailable`. They belong to ADR-NODE-API (23), REQ-NODE-API (8) and five other items.
- REQ-NODE-API has no Rust test. The gate `tests-passed` cannot pass for it, and a run can never be `--complete test_case`.

The Node tests do run and pass in `pnpm run test` and in CI. Only Mara's view of them is missing.

Options, cheapest first:

- [ ] Ask Mara for a `node-test` reporter profile for the JUnit XML of `node --test`, then convert both reports in one array.
- [ ] Otherwise assess running the Node tests with Vitest, whose JSON report Mara reads. This changes a dependency of the package.
- [ ] Once Mara reads both reports, add the three result views and the gate to [the Verification section](../AGENTS.md).

See [REQ-NODE-API and ADR-NODE-API](../docs/interface.mara.md).
