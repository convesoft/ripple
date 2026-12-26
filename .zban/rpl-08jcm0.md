---
title: Fail the checks when a test did not run or a change lost a check
status: todo
type: task
parent: rpl-9ybw0t
blocked_by:
  - rpl-cpkdbc
discovered_from: rpl-4j4zz0
created_at: 2026-12-26T11:13:27Z
---

CI runs only `pnpm run checks`. A test that the runner stops discovering, or a pull request that removes a `@mara verifies` link, leaves it green.

Once Mara reads both test reports (rpl-cpkdbc), make the checks fail in both cases.

- [ ] After the tests, convert the nextest and Vitest reports with `pnpm mara results read` and require, with `--complete test_case`, that `test-execution` shows every test in source as `pass` and `unmatched-cases` is empty.
- [ ] Compare the candidate with its merge base using `verification-snapshot`, `verification-changes` and `test-changes`. Fail on `loss`, and on `ambiguous`, `review` or `unavailable` unless the project records why.
- [ ] Put the logic in a reviewed script that `pnpm run checks` calls. Change `.github/workflows/ci.yml` only where the comparison needs it, such as the fetch depth.
- [ ] Faulty controls in a scratch copy: a test renamed so the runner skips it, and a removed `@mara verifies` marker. Each must fail the checks.
- [ ] Record the commands in the Verification section of AGENTS.md.
