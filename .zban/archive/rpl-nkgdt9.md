---
title: Share Ripple’s T3 Code worktree setup in t3.json
status: done
type: task
created_at: 2026-12-25T07:42:02Z
closed_at: 2026-12-25T07:44:04Z
---

Make the dependency setup for the [Ripple workspace](../../docs/decisions.mara.md#01MAN09V1WKZC48F0R09B7CMGW) under ADR-WORKSPACE available on every machine. The original script lives in one machine's T3 Code project settings. New worktrees need Nx before the agent starts.

- [x] Register `Install dependencies` with the same command and worktree settings as the saved script.
- [x] Document when to import the script and how to set up a worktree manually.
- [x] Compare the entry with the saved settings and run it in a clean checkout before the project checks.

## Summary of Changes

Added `Install dependencies` to [t3.json](../../t3.json). Kept the saved name to avoid a second entry. The [agent guide](../../AGENTS.md#commands) explains when to import the script and how to install dependencies manually. The Mara MCP override stays in T3 Code project settings.

The entry matched the saved script and passed the [T3 Code schema](https://t3.codes/schema/t3.json). In a clean checkout, `pnpm install --frozen-lockfile` installed Nx and left the lockfile unchanged. The import and worktree trigger were not exercised in T3 Code.

`pnpm run checks` passed all six tests, formatting, Clippy, Mara validation and zban checks. `pnpm run check:assumptions` passed separately. Mara found no lost tests or verification links.
