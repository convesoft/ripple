---
title: Fail the checks when a test did not run or a change lost a check
status: done
type: task
parent: rpl-9ybw0t
blocked_by:
  - rpl-cpkdbc
discovered_from: rpl-4j4zz0
created_at: 2026-12-26T11:13:27Z
closed_at: 2026-12-26T11:48:52Z
---

CI runs only `pnpm run checks`. A test that the runner stops discovering, or a pull request that removes a `@mara verifies` link, leaves it green.

Once Mara reads both test reports (rpl-cpkdbc), make the checks fail in both cases.

- [x] After the tests, convert the nextest and Vitest reports with `pnpm mara results read` and require, with `--complete test_case`, that `test-execution` shows every test in source as `pass` and `unmatched-cases` is empty.
- [x] Compare the candidate with its merge base using `verification-snapshot`, `verification-changes` and `test-changes`. Fail on `loss`, and on `ambiguous`, `review` or `unavailable` unless the project records why.
- [x] Put the logic in a reviewed script that `pnpm run checks` calls. Change `.github/workflows/ci.yml` only where the comparison needs it, such as the fetch depth.
- [x] Faulty controls in a scratch copy: a test renamed so the runner skips it, and a removed `@mara verifies` marker. Each must fail the checks.
- [x] Record the commands in the Verification section of AGENTS.md.

## Summary of Changes

`pnpm run checks` now removes both test reports, runs the tests without the Nx cache, and then calls `scripts/check-verification.sh`. The script fails when a test in source did not run and pass, when a reported case fits no single test, or when the change lost a check that its merge base with `origin/main` had. CI checks out the whole history so that the merge base exists.

- `loss`, `unavailable` and a missing `complete` row fail. So does a missing merge base, because nothing then shows that the checks are still there. When the base is the candidate, as on a push to `main`, the script says so and passes: the pull request already made the comparison.
- `review` and `ambiguous` are printed only. Over the last 40 commits on `main`, 19 gave `review` for edited accepted decisions and 3 gave `ambiguous` for a renamed test or linked function. None gave `loss`. One gave `unavailable`, when it added TypeScript to the scanned languages.

Proof: `pnpm run checks` passes with 398 of 398 tests. In scratch clones it failed, naming the cause, for an ignored Rust test (`not_run`), a removed `@mara verifies` marker (`link-lost`, while `mara project validate` stayed green), and old reports left in place while neither runner wrote one. An unhandled rejection in a Vitest file, whose report still showed every test as passed, stopped the run before the script.

Ruled out:

- Accepting a report that the Nx cache restores. It is the report of an earlier run.
- Registering the script as a command of its own. Without the run before it, it cannot tell an old report from a new one.
- Passing when the merge base is missing. A shallow checkout would then switch the comparison off unnoticed.

An intended loss, such as a retired requirement, and a change of the Mara scan settings have no way past the check yet.

## Review round 1

An independent review found two faults in `scripts/check-verification.sh`. Both are fixed.

- A lost link passed as a rename. Mara pairs every unclear old link with each new link that it could be, and does not count them. The script now counts both sides for each contract and relation, and fails with the rows when there are fewer new links than old ones. Equal or greater counts are still only printed. None of the last 45 commits on `main` would have failed this.
- A signal during the creation of the base worktree could leave its registration or its files. INT and TERM now have traps of their own, so Bash waits for the running command before it cleans up. The cleanup also removes a worktree that Git still holds locked.

Proof, in scratch clones: two linked tests renamed with one of their markers removed, and five links reduced to one, both fail and name the rows. One renamed linked test passes. Ten signals during a slowed worktree creation left `git worktree list` and the scratch directory unchanged, where the earlier script left something behind in four of them.

Ruled out: `git worktree prune`, because it would also drop the registrations of other worktrees whose directories are missing.

The count covers a whole contract and relation. A link lost in one file still passes when another file of the same contract gained one more than it lost.
