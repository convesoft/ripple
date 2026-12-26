---
title: Let Mara read the results of the Node tests
status: done
type: task
priority: low
parent: rpl-9ybw0t
discovered_from: rpl-4j4zz0
created_at: 2026-12-26T11:07:21Z
closed_at: 2026-12-26T11:12:49Z
---

The Node tests in `packages/ripple/tests` write JUnit XML from `node --test` to `target/node-test/ripple.xml`. The pinned Mara has no reader for that report (`node_modules/@convesoft/mara/docs/results.mara.md` lists nextest, vitest, pytest, bats, apex, go-test, pg_prove and lspec). `mara results read` therefore covers only the nextest report.

Measured at 2839af5 with a full `pnpm run test`:

- `test-execution` shows 369 Rust tests as `pass` and all 29 Node tests as `unavailable`.
- `test-results` shows 38 links to Node tests as `unavailable`. They belong to ADR-NODE-API (23), REQ-NODE-API (8) and five other items.
- REQ-NODE-API has no Rust test. The gate `tests-passed` cannot pass for it, and a run can never be `--complete test_case`.

The Node tests do run and pass in `pnpm run test` and in CI. Only Mara's view of them is missing.

Options, cheapest first:

- [x] Not taken, since the maintainer chose Vitest: ask Mara for a `node-test` reporter profile for the JUnit XML of `node --test`, then convert both reports in one array.
- [x] Otherwise assess running the Node tests with Vitest, whose JSON report Mara reads. This changes a dependency of the package.
- [x] Once Mara reads both reports, add the three result views and the gate to [the Verification section](../AGENTS.md).

See [REQ-NODE-API and ADR-NODE-API](../docs/interface.mara.md).

## Summary of Changes

- The Node tests run with Vitest 5.1.2, the version that Mara uses. It is a development dependency of the workspace root, so the published package has no new dependency.
- The three test files changed only their import and the names of the hooks `beforeAll` and `afterAll`. All 29 tests, their assertions and their `@mara` markers are the same.
- The `test` target writes Vitest's JSON report with the line of each test to `target/node-test/ripple.json`. It removes the old report first, so a run that fails to start leaves none.
- `packages/ripple/vitest.config.ts` keeps what the tests had under `node --test`: a process for each file and no time limit. Vite's cache goes to `target/vite`. The type check covers this file.
- AGENTS.md names the new report and says how to see the results in Mara.

Proof: `pnpm run checks` passed with 369 Rust tests and 29 Node tests. With both reports converted by `pnpm mara results read` and joined, under `--complete test_case`:

- `test-execution` shows 398 tests, all `pass`. `test-results` shows 673 links, all `pass`.
- `unmatched-cases` has 0 rows, and `tests-passed --id REQ-NODE-API` passes.
- In a scratch copy with one wrong assertion, Vitest exits with 1 and the report has that one test as failed.

Ruled out:

- A `node-test` reader in Mara. The maintainer chose Vitest.
- Vitest's JUnit report. It has no line for a test, and Mara does not read it.
- Vitest's default limits of 5 s for a test and 10 s for a hook. The tests and hooks build Rust projects, and one test took 4.6 s on a fast machine.
