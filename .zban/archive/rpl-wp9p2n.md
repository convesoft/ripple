---
title: Give the repository a remote, CI and pull request rules
status: done
type: task
created_at: 2026-12-24T20:45:41Z
closed_at: 2026-12-25T07:51:39Z
---

Give the [Ripple workspace](../../docs/decisions.mara.md#01MAN09V1WKZC48F0R09B7CMGW) under ADR-WORKSPACE a public repository and a way to merge independent changes after review and checks. The maintainer chose public visibility. Track package publication separately in rpl-18rrta.

- [x] Publish the existing `main` history at [convesoft/ripple](https://github.com/convesoft/ripple).
- [x] Require pull requests, resolved conversations, the GitHub Actions check and the squash merge queue on `main`.
- [x] Run `pnpm run checks` on pull requests and queued merges with a compatible Mara.
- [x] Document worktree ownership, review and automatic merging in the agent guide.

## Summary of Changes

Published the seven existing commits on `main`. The [ruleset](https://github.com/convesoft/ripple/rules/30486088) requires a PR, resolved conversations, the `Ripple checks` job from GitHub Actions, and a squash merge through the queue. GitHub tests the combined changes, so parallel authors can skip routine updates from `main`. An independent agent reviews the pushed commit. Requiring a second GitHub account would block agents that share the author's account.

Added the [workflow](../../.github/workflows/ci.yml), [PR template](../../.github/pull_request_template.md), and [agent instructions](../../AGENTS.md#pull-requests). CI builds a pinned Mara until rpl-ak9ged. Version 0.4.1-rc.2 cannot validate Ripple's comparison rules.

Checked the public clone and read back the active rules. `actionlint` and `pnpm run check:assumptions` passed. In a fresh clone with an empty Mara cache, the workflow's final step passed all six tests, formatting, Clippy, Mara and zban. The first PR exercises the hosted build and the queue.
