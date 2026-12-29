---
title: Declare the project commands in dev.toml with set-up-project-commands
status: done
type: task
created_at: 2026-12-29T16:30:04Z
closed_at: 2026-12-29T16:42:55Z
---

`AGENTS.md` still sends agents to commands in `t3.json` and to Berth hooks. The skills now read `dev.toml`, which Mara and nx-rust already have.

- [x] Declare setup, build, test, check, assumptions, the selection reference check and checks in `dev.toml`
- [x] Keep only the worktree hook in `t3.json`
- [x] Run each command in a clean checkout and compare it with the direct command, for a pass and for a failure
- [x] Rewrite the Commands section of `AGENTS.md` and replace the old names elsewhere

## Summary of Changes

- `dev.toml` declares setup, build, test, check with the variant assumptions, verify selection and checks. `t3.json` keeps the worktree hook, which now runs `dev setup`. `AGENTS.md` describes the commands and no longer names Berth.
- `dev build` prints compiler errors. The command that `AGENTS.md` gave before only named a log file.
- The same pull request updates the project description and the review rule for fixes in `AGENTS.md`, which the maintainer approved.

Proof, in a clean clone on Linux x86-64 with `dev` 0.5.1:

- `dev setup` and every task exited 0. `dev test` ran 378 nextest and 29 Node tests. `dev checks` found 407 tests in source, all passed, and no lost check. It also passed in the issue's worktree.
- `dev test -- --projects=cargo-ripple -- --test identities` ran the 5 tests of that file, and `dev test -- --projects=ripple -- contract` ran one of the three Node test files.
- With a failing test, a format error, an unknown Mara marker, a failing reference check and a syntax error, each task gave the exit status of its direct command: 100 for `dev verify selection` and 1 for the others.

Ruled out:

- `checks` as a group of tasks in `needs`. `pnpm run checks` removes old reports, skips the Nx cache and judges the new reports in a fixed order, and CI runs it too.
- A variant for affected tests. Ripple does not select its own tests yet.

`.berth.toml` stays, although `dev` ignores it.
