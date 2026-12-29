---
title: Select fewer tests for ordinary commits
status: todo
type: epic
created_at: 2026-12-29T16:22:14Z
---

An ordinary commit in Mara makes Ripple select nearly the whole suite. Ripple narrows an edit inside a function well, but a new function or a changed `use`, `const` or type has the effect `packages`. The maintainer asked for this scope on 2026-12-29.

## Evidence

- Mara's replay playground, step 2: 764 of 764 tests selected. Step 90: 782 of 1,015. Most of them have the reason `uncertain-change` alone. Both runs used 243aa98 and passed.
- In the last 100 commits of Mara that change production Rust code, about 77 change something outside a function body or add a function, and 61 add one. This is a rough text match on the diffs and no run of Ripple.
- The five Mara edits in rpl-4j4zz0 changed existing code and selected 16 to 266 tests, so they do not show this.

## Plan

1. rpl-v918n6 makes the playground below the usual place to try every change of Ripple on Mara. Do this first.
2. The prototype rpl-f17z88 decides whether comparing compiled code is worth building. It changes nothing in `crates/`, so it can run beside other work.
3. If it is, rpl-699fr0 builds it into the selection. That touches `selection.rs` and the baseline format, so do it after the known misses in `reference_selection/corpus.toml`, or agree on the order with their lead.
4. rpl-x5vw0q narrows a file with a closure in a constant. Do it after the pull requests 58 to 62 of rpl-4j4zz0 have landed, or fold it into rpl-699fr0 if the prototype shows that comparing compiled code solves it too.
5. The order of tests and the refresh after a run come next. They gain more once selections are small.
6. rpl-ybj4e8 (coverage of killed children) is an investigation beside step 5. The maintainer added it on 2026-12-29. It first uses the table of rpl-f17z88 to measure what the rules for these tests cost, and stops there if that is little.
7. rpl-14tydt (file tracing) stays as it is. It mostly replaces path rules.

Not in scope: predicting from past results which tests to skip. It conflicts with GOAL-TRUST.

## The playground

The branch `playground/ripple-replay` of Mara replays 428 commits, 100 of them numbered steps that change production code. It is on GitHub, at 921c1f36. Never merge it. Its `playground/README.md` explains the commands. The central clone `~/Work/github.com/convesoft/mara-playground` holds its builds. Do not work there, but add a worktree:

```sh
git -C ~/Work/github.com/convesoft/mara-playground worktree add --detach "$DIR"   # an absolute path
cd "$DIR" && dev setup
dev step 90 before && dev baseline
dev step 90 && dev select
```

`cargo-ripple` must be on `PATH`. All 100 steps compile. The tests ran only at steps 2, 42 and 90. The commands leave out `mara::hosts` and `mara::performance`.

See [GOAL-FOCUSED-TESTS](../docs/product.mara.md) and [ADR-CHANGE-EFFECTS](../docs/selection.mara.md).
