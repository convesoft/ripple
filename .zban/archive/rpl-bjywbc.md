---
title: Restore the delegation table and Mara acceptance rules in the agent guide
status: done
type: task
discovered_from: rpl-pewvy3
created_at: 2026-12-25T08:23:22Z
closed_at: 2026-12-25T08:24:54Z
---

Restore Mara’s five model and reasoning defaults in [the agent guide](../../AGENTS.md#delegation). Explain when to accept a change, how structural and behavioral proof differ, and which records a maintainer-approved waiver requires. This changes contributor instructions only. The project decisions, including ADR-WORKSPACE, stay unchanged.

## Summary of Changes

Restored the five delegation rows, user overrides and fallback order. Inheriting the lead’s model leaves no independent model for second opinions. Documented when to accept Draft items, how to preserve Accepted status, and the proof and waiver rules in [Mara’s invariants](../../.mara/rules/invariants.dl).

The delegation table matched Mara’s agent guide exactly. T3 listed all five models and reasoning levels. `mara query view enforcement-map --limit 100` showed no missing checks on Accepted items. `pnpm run checks` and `pnpm run check:assumptions` passed. All six tests ran. Mara found no lost tests or verification links.
