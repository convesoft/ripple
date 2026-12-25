---
title: Decide which eligible tests a set of changes selects
status: done
type: feature
parent: rpl-9ybw0t
created_at: 2026-12-25T13:31:22Z
closed_at: 2026-12-25T13:51:57Z
---

`select`, `run`, and `collect --diff` need one rule for what a change selects. Build it as a library function without a command, so each of the three can call it.

See [ADR-CHANGE-EFFECTS, REQ-ITEM-CHANGES, REQ-UNCERTAIN-CHANGES, REQ-TEST-SCOPE](../docs/selection.mara.md) and [ADR-SELECT-REPORT](../docs/interface.mara.md). Both decisions are Draft until the maintainer approves them. Do not start before that.

The inputs already exist: `Baseline` (`baseline.rs`), `WorkspaceSnapshot::changes_to` and `SourceChanges` (`items/`), `Configuration::matches` (`config.rs`), and `TestSuite` (`nextest/discovery.rs`).

- [x] Step one, without a build: give each changed path its effect (`harmless`, `tests`, `packages`, `unbounded`) with its causes, covering tests, and programs. Keep the mapping from each `Uncertainty` to an effect in one table.
- [x] Find the local package of a path and the local packages that depend on it, through normal, development, and build dependencies. List the files that the context read, so that a manifest with an equal input is `harmless`.
- [x] Step two: give each eligible test every reason that applies (`changed-item`, `changed-file`, `uncertain-change`, `path-rule`, `new-test`, `coverage-gap`). A test without a reason is left out. A stored test that is absent or excluded gets no verdict.
- [x] Test each row of both tables in ADR-CHANGE-EFFECTS, a rule with `none()` that explains a path, a rename, an ambiguous function, and a dependent package that a change in its dependency selects.

## Summary of Changes

- `selection::select` owns both steps and does no I/O. It gives each changed path its effect, then calls the caller's `list` closure only if no path is unbounded. Its answer is the full suite, or a map from each selected test to a nonempty list of reasons.
- `CurrentInputs::read` returns the context, the files below the root that it read, and the graph of local packages. `Context::current` keeps its signature and calls it.
- `Configuration::explained` names the changed paths that a rule matches, without a build.
- ADR-CHANGE-EFFECTS and the requirements stay Draft. `tests/selection.rs` verifies ADR-CHANGE-EFFECTS, REQ-ITEM-CHANGES, REQ-UNCERTAIN-CHANGES and REQ-TEST-SCOPE.

Proof: `pnpm run checks`.

How the decision was read where it leaves room:

- A path that only a rule accounts for has the effect `tests`, without covering tests. A rule does not narrow a change to Rust code.
- For `packages`, tests with hits in the file are selected too, whatever their package. Their reason is `uncertain-change`.
- Functions are compared with what each test recorded, so evidence older than the refresh point selects its test even if the file has not changed since.
- An edit to only comments or formatting is `harmless`, even in a file with hits outside every function.

Ruled out:

- Resolving the whole dependency graph. It can need the network and a lockfile that does not exist yet. Instead, a local package that enters through `paths`, `[patch]` or `[replace]` counts as a dependency of every local package.
- Comparing only the sets of hashes. Two bodies that trade places between `impl` blocks under opposite `cfg`s leave the set as it was.

After review:

- An edit to a build script or to a Rust file of a procedural macro package reaches the package and its dependents, since that code leaves no hit.
- So does an unchanged function that moved, can observe it, and can run or generate code during compilation.
- A Cargo configuration file that sets nothing counts as read by the context. A declared `runtime` file does not.
