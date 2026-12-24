# AGENTS.md

## Project

Ripple runs only the tests a change affects, for Rust workspaces tested with cargo-nextest. It succeeds cargo-affected for the projects of convesoft and is to ship the crate `cargo-ripple` and a binary for Node that nx-rust uses. The Rust workspace is in `crates/`, Nx runs every build and check through `@convesoft/nx-rust`, `docs/` specifies the behavior with Mara and zban tracks the work in `.zban/`.

The library defines shared types for the first collection workflow. The command is still a placeholder. [Background](docs/background.mara.md) records what Mara and nx-rust learnt from cargo-affected.

## Workflow

- Use `$increment` for each issue, from grounding through merge. This file gives it the commands, the hand-in rules and what only this repository requires. Where the two differ, this file wins.
- Each issue has one outcome and names the Mara IDs it implements. A decision made while working goes into a Mara document, not only into an issue.
- Get maintainer approval for changes to user-visible behavior, persisted formats, scope, Accepted items, data safety or security requirements. File the question and your recommendation in an issue tagged `maintainer` that blocks yours, return yours to `todo` and continue with other work.
- Skip issues tagged `maintainer` or `deferred`.

## Mara documents

- Read and change `docs/` with Mara: its MCP tools, or the `mara` CLI where a skill names a command. The lean template here needs a Mara newer than the release 0.4.1-rc.2 (rpl-ak9ged); `scripts/check-assumptions.sh` says which binary it takes.
- Start at [the docs index](docs/index.mara.md). Keep durable knowledge in `docs/**/*.mara.md` and list each page in the index. README, AGENTS.md and issues link to it.
- Keep unresolved matters as bullets under `## Open questions` on the topic page. Remove the bullet when you settle it.
- This repository uses the lean template: goals, requirements, decisions and risks. Keep the schema, rules and configuration in `.mara/` aligned with the shipped template except for the configured code languages.
- Markers count only in comments of indexed files: `crates/**/*.rs`.
- Each accepted requirement, and each accepted decision with `Enforcement`, needs a `verifies` or `enforces` marker. An `implements` marker proves nothing. Report missing proof to the maintainer. Never lower acceptance or invent a waiver.
- Before committing, run `project fix`, `schema validate` and `project validate`.

## Engineering

- Tests run in disposable projects in temporary directories, with their own configuration and Git state. They never touch the checkout or global configuration.
- A failure preserves the user's data, a stored baseline among it, and reports a diagnostic the user can act on.
- Every persisted or public format has its own version, starting at 1.
- What another program reads, such as a report, an exit status or a database, is a public format.

## Commands

Run from the repository root with `NX_DAEMON=false NX_USE_LOCAL=true`. Register every command for a skill in [t3.json](t3.json) with `/set-up-project-commands`. Durations are approximate.

| Name | Runs | Duration | Tests run |
| --- | --- | --- | --- |
| `test` | The full suites of every project: `pnpm run test`. | 1 s | All nextest cases and doctests. |
| `check` | Formatting and Clippy: `pnpm run check`. | 1 s | None. |
| `check:assumptions` | `mara project validate` and `zban check`: `pnpm run check:assumptions`. | 1 s | None. |

- `pnpm run checks` runs the three together before submission. Run `pnpm install --frozen-lockfile` once in a fresh worktree.
- `test` writes one JUnit report per crate to `target/nx-rust/junit/<crate>.xml`.
- A new machine needs the toolchain of `rust-toolchain.toml`, cargo-nextest, Node and pnpm.
- Berth hooks apply [the checkout rules](.berth.toml).

## Commits

- Conventional Commits without scopes: `<type>: <description>`, with `!` for a breaking change. Types: `feat`, `fix`, `docs`, `refactor`, `perf`, `test`, `build`, `ci`, `chore`.
- Commit a completed, verified change as one logical commit. Stage only intended files, and include the zban issue files the change touches.
- Never amend, force-push or push to `main`.
- Publishing to crates.io or npm is the maintainer's, until a release workflow exists.

## Pull requests

The repository has no remote yet (rpl-wp9p2n). Until it has one, commit on a branch per issue and hand the branch to the maintainer. The rules for pull requests, review and merging come with the remote.

## Writing

Keep README within 60 lines and AGENTS.md within 120 lines.
