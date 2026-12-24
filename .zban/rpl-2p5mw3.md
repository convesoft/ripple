---
title: "Ground Ripple: goals, requirements and first decisions"
status: todo
type: task
tags:
  - maintainer
created_at: 2026-12-24T20:45:33Z
---

Goal: `docs/` holds Ripple's goals, its first requirements and the decisions that shape the tool, each agreed with the maintainer, and the work is split into issues.

Context: the repository holds a placeholder crate and [the background](../docs/background.mara.md), which records what Mara and nx-rust learnt from cargo-affected and what the maintainer has settled: a new project, the crate `cargo-ripple`, a binary for Node for nx-rust. It decides nothing else.

Decisions the background leaves open:

- Start from cargo-affected's code (`MIT OR Apache-2.0`, upstream commit c21ef98) or write anew, and what to keep of its design: the runner shim in nextest's target runner, the SQLite database of line ranges, the fingerprint of the build.
- What the first release must do for Mara and nx-rust to replace cargo-affected, and what waits: of the thirteen candidates, which are requirements of the first release.
- The interface for other programs: commands, a versioned JSON result, exit statuses that tell a refusal with intact data from a failure, a report of capabilities, and what the binary for Node exposes.
- Whether nextest stays a requirement, as the background recommends.
- The layout of the workspace: one crate, or a library with the command and the Node binding beside it.

- [ ] Read the background and its sources in convesoft/mara and convesoft/nx-rust
- [ ] Propose goals, requirements and decisions to the maintainer, with a recommendation on each open decision
- [ ] Record what the maintainer agrees to in `docs/` and list each page in the index
- [ ] File the issues of the first release
