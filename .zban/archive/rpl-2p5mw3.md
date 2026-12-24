---
title: "Ground Ripple: goals, requirements and first decisions"
status: done
type: task
tags:
  - maintainer
created_at: 2026-12-24T20:45:33Z
closed_at: 2026-12-24T21:52:06Z
---

Goal: `docs/` holds Ripple's goals, its first requirements and the decisions that shape the tool, each agreed with the maintainer, and the work is split into issues.

Context: the repository holds a placeholder crate and [the background](../../docs/background.mara.md), which records what Mara and nx-rust learnt from cargo-affected and what the maintainer has settled: a new project, the crate `cargo-ripple`, a binary for Node for nx-rust. It decides nothing else.

Decisions the background leaves open:

- Start from cargo-affected's code (`MIT OR Apache-2.0`, upstream commit c21ef98) or write anew, and what to keep of its design: the runner shim in nextest's target runner, the SQLite database of line ranges, the fingerprint of the build.
- What the first release must do for Mara and nx-rust to replace cargo-affected, and what waits: of the thirteen candidates, which are requirements of the first release.
- The interface for other programs: commands, a versioned JSON result, exit statuses that tell a refusal with intact data from a failure, a report of capabilities, and what the binary for Node exposes.
- Whether nextest stays a requirement, as the background recommends.
- The layout of the workspace: one crate, or a library with the command and the Node binding beside it.

- [x] Read the background and its sources in convesoft/mara and convesoft/nx-rust
- [x] Propose goals, requirements and decisions to the maintainer, with a recommendation on each open decision
- [x] Record what the maintainer agrees to in `docs/` and list each page in the index
- [x] File the issues of the first release

## Summary of Changes

Recorded the agreed scope in the [Ripple index](../../docs/index.mara.md). The [first release](../rpl-9ybw0t.md) has 15 issues. File selection follows the release. Continuous profiles and file tracing need separate investigations.

Use a fresh implementation with Rust item hashes and optional Git. The old selector depended on line ranges. Retain nextest and use a target runner only for explicit collection. Ship one Cargo package and expose its executable to Node through a typed API. An addon would still need a runner executable.

The following Mara items cover the release.

- [product](../../docs/product.mara.md) covers GOAL-FOCUSED-TESTS, GOAL-TRUST, GOAL-INTEGRATION, ADR-CANDIDATES.
- [selection](../../docs/selection.mara.md) covers ADR-ITEM-HASHES, ADR-OPTIONAL-GIT, REQ-ITEM-CHANGES, REQ-WORKSPACE-CHANGES, REQ-TEST-SCOPE, REQ-INPUT-RULES, REQ-UNCERTAIN-CHANGES, REQ-RUN-PLAN, RISK-INDIRECT-INPUTS.
- [collection](../../docs/collection.mara.md) covers ADR-EXPLICIT-COLLECTION, ADR-NEXTEST, REQ-FULL-COLLECTION, REQ-DIFF-COLLECTION, REQ-INSTRUMENTATION, REQ-ATTRIBUTION, REQ-PROFILE-RECOVERY, REQ-COLLECTION-RESULTS, RISK-LOST-CHILD.
- [baseline](../../docs/baseline.mara.md) covers ADR-BASELINE, REQ-PATH-BASE, REQ-CONTEXT, REQ-PUBLISH-BASELINE, REQ-READ-ONLY, REQ-BASELINE-IDENTITY, REQ-REFRESH-OUTCOME.
- [interface](../../docs/interface.mara.md) covers ADR-SEPARATE-SELECTION, REQ-FORMAT-VERSIONS, REQ-CAPABILITIES, REQ-JSON, REQ-EXIT-STATUS, REQ-STATUS, REQ-SELECTION-REPORT, REQ-NODE-API, REQ-PLATFORMS.
- [decisions](../../docs/decisions.mara.md) covers ADR-INDEPENDENT-IMPLEMENTATION, ADR-WORKSPACE, ADR-NODE-DISTRIBUTION.
- [index](../../docs/index.mara.md) covers ADR-FIRST-RELEASE.

Mara schema and project validation passed. The verification and test comparisons with `66da873` completed without changes to existing checks. `pnpm run check:assumptions` and `pnpm run checks` passed. Each draft requirement has a goal and a release issue. The placeholder test cannot prove any of the new behavior.
