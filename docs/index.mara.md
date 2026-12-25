# Ripple

Ripple runs only the tests a change affects, for Rust workspaces tested with cargo-nextest.

- [Background](background.mara.md): what Mara and nx-rust learnt from cargo-affected, as starting material.

---

<a id="01MAN09V2MV5Y6P3KDVFHT1TFK"></a>

## Replace cargo-affected in Mara and nx-rust

| Type | Decision |
| --- | --- |
| ID | ADR-FIRST-RELEASE |
| Status | Accepted |
| Contributes to | [GOAL-FOCUSED-TESTS](product.mara.md#01MAN0664NQS8MCDD26R0PZBJ7) |
| Contributes to | [GOAL-TRUST](product.mara.md#01MAN06650NNJJYQSNCCFY5PRB) |
| Contributes to | [GOAL-INTEGRATION](product.mara.md#01MAN066597S07J0H47SE1TGH7) |

The first release replaces cargo-affected for local development and CI on Linux x86-64 and ARM64. Ship the Cargo command and typed Node API together so nx-rust can use the same selection without inspecting SQLite or parsing error messages.

These pages specify the planned release. The decisions are accepted. Requirements stay in Draft until a check proves the behavior.

- Review the [goals and scope](product.mara.md) for all fourteen proposals.
- See how [selection](selection.mara.md) handles changes to Rust items and gaps in coverage.
- Read about [explicit collection](collection.mara.md) with nextest and child processes.
- Check when you can [reuse a baseline](baseline.mara.md) across worktrees and CI.
- Look up [commands, reports, and exit statuses](interface.mara.md) for the CLI and Node API.
- See why the [implementation](decisions.mara.md) uses one Cargo package and a native executable for Node.
