---
title: Squash reviewed pull requests as soon as checks pass
status: done
type: task
discovered_from: rpl-wp9p2n
created_at: 2026-12-25T08:11:37Z
closed_at: 2026-12-25T08:12:17Z
---

The maintainer chose direct squash auto-merge for the [Ripple workspace](../../docs/decisions.mara.md#01MAN09V1WKZC48F0R09B7CMGW) under ADR-WORKSPACE. Check the combined changes on `main` after merging. Keep independent review for each pushed commit.

- [x] Remove the merge queue from the active GitHub rules. Keep the required PR check, resolved conversations, and squash merges.
- [x] Run the same checks on PRs and pushes to `main`. Preserve the cache for the pinned Mara build.
- [x] Document direct auto-merge and what to do if the merged changes break `main`.

## Summary of Changes

Removed the queue from the [main ruleset](https://github.com/convesoft/ripple/rules/30486088). Compared the rules before and after the change. Every other protection stayed in place. The [agent guide](../../AGENTS.md#pull-requests) calls for independent review, direct squash auto-merge and a follow-up check on `main`.

Removed the `merge_group` trigger from the [workflow](../../.github/workflows/ci.yml). The two builds for PR #1 saved the same Mara key under different refs. GitHub restricts a pull request's cache to that PR. Kept the existing cache key and the push run on `main` so later PRs can reuse those binaries.

`actionlint`, `pnpm run checks` and `pnpm run check:assumptions` passed. Six tests ran. Mara found no lost tests or verification links. The workspace in ADR-WORKSPACE is unchanged.
