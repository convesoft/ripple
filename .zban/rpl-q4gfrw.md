---
title: Decide which eligible tests a set of changes selects
status: todo
type: feature
parent: rpl-9ybw0t
created_at: 2026-12-25T13:31:22Z
---

`select`, `run`, and `collect --diff` need one rule for what a change selects. Build it as a library function without a command, so each of the three can call it.

See [ADR-CHANGE-EFFECTS, REQ-ITEM-CHANGES, REQ-UNCERTAIN-CHANGES, REQ-TEST-SCOPE](../docs/selection.mara.md) and [ADR-SELECT-REPORT](../docs/interface.mara.md). Both decisions are Draft until the maintainer approves them. Do not start before that.

The inputs already exist: `Baseline` (`baseline.rs`), `WorkspaceSnapshot::changes_to` and `SourceChanges` (`items/`), `Configuration::matches` (`config.rs`), and `TestSuite` (`nextest/discovery.rs`).

- [ ] Step one, without a build: give each changed path its effect (`harmless`, `tests`, `packages`, `unbounded`) with its causes, covering tests, and programs. Keep the mapping from each `Uncertainty` to an effect in one table.
- [ ] Find the local package of a path and the local packages that depend on it, through normal, development, and build dependencies. List the files that the context read, so that a manifest with an equal input is `harmless`.
- [ ] Step two: give each eligible test every reason that applies (`changed-item`, `changed-file`, `uncertain-change`, `path-rule`, `new-test`, `coverage-gap`). A test without a reason is left out. A stored test that is absent or excluded gets no verdict.
- [ ] Test each row of both tables in ADR-CHANGE-EFFECTS, a rule with `none()` that explains a path, a rename, an ambiguous function, and a dependent package that a change in its dependency selects.
