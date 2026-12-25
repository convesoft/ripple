---
title: Inspect baseline compatibility without writing to SQLite
status: done
type: feature
parent: rpl-9ybw0t
blocked_by:
  - rpl-r2kj12
  - rpl-2qz9cf
created_at: 2026-12-24T21:48:51Z
closed_at: 2026-12-25T11:02:17Z
---

nx-rust checks the baseline before hashing a task. A temporary SQLite journal can prevent a concurrent task from using the snapshot.

See [ADR-BASELINE, ADR-REFRESH-POINT, REQ-READ-ONLY, REQ-CONTEXT, REQ-BASELINE-IDENTITY](../docs/baseline.mara.md), [REQ-STATUS](../docs/interface.mara.md).

- [x] Implement `cargo ripple status --json` without building or listing tests. Report the identity, path base, retained revisions, coverage gaps, and observed executables.
- [x] Compare build and runtime inputs, including declared environment values. Explain each mismatch. Show that changing only the test thread count preserves compatibility.
- [x] Watch the baseline directory throughout inspection. Check a missing, incompatible, and usable baseline, including one copied to a shallow checkout. Verify that no side files appear.

- [x] Inspect a snapshot with retained coverage from A and a successful refresh at B. Check the reported comparison point and snapshot identity independently of each test's coverage origin.

## Shared contracts

Compare with `baseline::Context::differences` and report from the stored `Header` ([ADR-CONTEXT-INPUTS](../docs/baseline.mara.md)). Digest each manifest without its `metadata` tables. Read declared inputs from the configuration in [ADR-CARGO-METADATA](../docs/interface.mara.md).

## Summary of Changes

- `status::status` returns the `status` report, version 1. Its states are `missing`, `usable`, `incompatible` and `unreadable` (ADR-STATUS-STATES, Draft).
- `baseline::Context::current` finds the inputs of a request. `collect` can call it with the user's own request, not the instrumented one. It needs `config::Workspace` and the root from `PathBase` or a snapshot.
- The configuration accepts `environment` and `runtime` (ADR-DECLARED-INPUTS, Draft).
- `baseline::history` relates a stored commit to `HEAD`.

Proof: `NX_DAEMON=false NX_USE_LOCAL=true pnpm run checks`. It passes, including the nine cases of `tests/baseline_status.rs`. Each run of `status` there goes through a `cargo` and a `rustc` that refuse to build or list tests. Each run also compares names, sizes, times and bytes in the baseline's directory, and the time of the directory itself.

Ruled out:

- A failing exit status for a missing or incompatible baseline. It would look the same as a broken tool.
- Working out which `cfg(...)` tables supply compiler flags. The context names all of them, so a flag for another target can make a baseline incompatible without need.
- `cargo metadata` with dependencies. It can write `Cargo.lock` and use the network.

## Review round 1

- `Context::current` records every source that can decide an input and resolves none of them. A new input, `packages`, holds the package selection (ADR-CONTEXT-INPUTS, approved by the maintainer on 2026-12-25).
- `Nextest` in `nextest/request.rs` is the one place that decodes options, reads Cargo's configuration and finds the nextest profile and its files. Collection uses it too.
- If `cargo config get` fails, `status` reports an `error` (approved with that condition).

Proof: `NX_DAEMON=false NX_USE_LOCAL=true pnpm run checks`. The new cases in `tests/baseline_status.rs` fail on the code before this round, except the one for a relative tool configuration, which nextest itself rejects.

Ruled out:

- Fixing each wrong precedence rule on its own. The next one would again report `usable` for other code.
- Asking `cargo config get` for a single setting. That answer mixes in environment variables, which the full listing leaves out.

## Review round 2

- The context includes by default and excludes by name. `nextest/options.rs` lists the options and `baseline/settings.rs` the Cargo settings without effect. Everything else goes into the new inputs `options` and `cargo-configuration`.
- ADR-CONTEXT-INPUTS states what the context covers. The content of wrappers, linkers, runners and scripts is outside it.
- `Nextest::require_own_build` rejects tests from an earlier build, for `status` and for discovery.
- `missing` is reported before the current inputs are found out.
- The dev profile optimizes `sha2`, since each test hashes the executable. `tests/baseline_status.rs` takes 5 s instead of 41 s.

Proof: `NX_DAEMON=false NX_USE_LOCAL=true pnpm run checks`. The regression cases in `tests/baseline_status.rs` fail on 753e772.

Ruled out:

- Reporting a missing baseline at its usual place without any tool. Only Cargo can name the workspace.
- Recording the file of every setting. A baseline copied to a machine with another home directory would never fit.

## Review round 3

- Every `--config` argument is part of `options`, with the parsed file it names and the files that one includes. Empty tables of Cargo's configuration count.
- Paths of programs and `[env]` entries keep `..`. Cargo itself removes `..` lexically from `paths` and path dependencies, so the search for manifests still does.
- A value is readable only if Ripple knows its name and knows that it holds no secret. `cargo-configuration` now lists each name with a digest. Errors of `cargo metadata` and `cargo config get` leave out Cargo's message if the request has `--config`.
- A `paths` override with the old `[project]` table counts. A pipe in place of a TOML file is an error. A damaged repository is an error, and one without a commit is not.
- `--jobs`, `--ff`, `--nff` and negative thread counts have no effect. Neither do `build.incremental`, `source`, `registries` and `registry`.

Proof: `NX_DAEMON=false NX_USE_LOCAL=true pnpm run checks`. The new cases in `tests/baseline_status.rs` fail on 7d130dc, except the one for the version of Cargo, which only adds proof.

Ruled out:

- Asking `cargo metadata` whether each directory below a `paths` override is a package. It takes a process for each manifest and fails for one that Cargo would skip.
- Telling a repository without a commit by the message of Git, which changes between versions.
