# AGENTS.md

## Project

Ripple selects the tests that a change affects in Rust workspaces that use cargo-nextest. It is not released yet. The [cargo-ripple package](crates/cargo-ripple/) holds the library and the command. The [Node API](packages/ripple/) starts the packaged command.

Use `$increment` for each issue, from grounding through merge. This file takes precedence. Start with the [docs index](docs/index.mara.md). The [background](docs/background.mara.md) explains why Mara and nx-rust need a replacement for cargo-affected.

## Commands

Run the commands of [dev.toml](dev.toml) with [`dev`](https://github.com/convesoft/dev) 0.5.1 or newer. `dev list` prints them. Change them with `/set-up-project-commands`. Without `dev`, run the commands in that file directly with its `[env]`.

Install the [pinned Rust toolchain](rust-toolchain.toml), cargo-nextest, Node, and pnpm. `dev doctor` names missing programs. T3 Code runs `dev setup` in each new worktree before the agent starts. In any other checkout, run it once. In a worktree it also copies the debug build of the main checkout, so run `dev test` there now and then. On a branch without `dev.toml`, run `pnpm install --frozen-lockfile` instead. On a new machine, also run `pnpm mara code add rust` and `pnpm mara code add typescript`, which the checks need.

On each machine, import **Install dependencies** from [t3.json](t3.json) in Ripple's T3 Code project settings, and again whenever it changes. T3 Code runs its own saved copy.

Durations are for warm builds on a 32-thread machine.

| Command | Tools and environment | Duration | Tests run | Report format and path |
| --- | --- | --- | --- | --- |
| `dev build` | Builds `target/debug/cargo-ripple` through Nx and `@convesoft/nx-rust`. | 11 s in a fresh clone, 2 s without a change | None | None |
| `dev test` | The full suites. The Node tests run in Vitest and also need Git, npm, `strip`, and `tar`. | 75 s, or 10 s when Nx replays an unchanged crate | All nextest cases, doctests, and Node tests | JUnit XML from nextest at `target/nx-rust/junit/<crate>.xml` and JSON from Vitest at `target/node-test/ripple.json` |
| `dev check` | rustfmt, Clippy, and the TypeScript compiler | 5 s | None | None |
| `dev check --variant assumptions` | Mara project validation and `zban check` | 1 s | None | None |
| `dev verify selection` | The [selection reference check](crates/cargo-ripple/tests/reference_selection.rs), which `dev test` includes | 5 s | One nextest case | None |
| `dev checks` | The full suites and both checks, without the Nx cache. After the tests, [check-verification.sh](scripts/check-verification.sh) checks their results and looks for lost checks. | 90 s to 2 min | Same as `dev test` | Same as `dev test` |

Run one Rust test file with `dev test -- --projects=cargo-ripple -- --test <name>`, or one Node test file with `dev test -- --projects=ripple -- <name>`. Either run replaces the report of its suite.

## Verification

- Run `mara query view affected-tests --input path=<repo-relative-path>` to find linked tests. Check the test reports to confirm which cases ran.
- To see the results in Mara, convert both reports of a full `dev test` with `pnpm mara results read` and join the two lists. [Test results](node_modules/@convesoft/mara/docs/results.mara.md) gives the options. With `--input candidate=<sha> --input test_case=@<file> --complete test_case`, run the views `test-execution` and `test-results`, the query `unmatched-cases`, and the gate `tests-passed --id <ID>`.
- Before accepting an item or committing, check `mara query view enforcement-map --limit 100` for missing or unavailable checks. Follow any cursor.
- `reference_selection` compares `select` with the tests that fail in a full nextest run and prints a table for each edit. When you fix or find an affected test that is left out, add or update its entry in the [corpus](crates/cargo-ripple/tests/reference_selection/corpus.toml). Record an open miss in `known-miss`, with its issue and exactly the tests left out. Run it alone with `dev verify selection`.
- Use disposable test projects in temporary directories, each with its own configuration and Git state. Tests must leave the checkout and global configuration untouched.
- Before committing, run `mara project fix`, `mara schema validate`, and `mara project validate` with the pinned release (`pnpm mara`).
- Run `git fetch origin` and `dev checks` before hand-in. It fails when a test in source did not run and pass, or when the change lost a test, a check, or an obligation that its merge base with `origin/main` had. Read the rows it prints under `to review`, such as renamed tests and edited decisions. They don't fail the run. A change that removes a check on purpose is blocked and needs the maintainer.

### Try a change on Mara

Use the branch [`playground/ripple-replay`](https://github.com/convesoft/mara/tree/playground/ripple-replay) of Mara for every measurement or trial on a real workspace. It replays 428 commits of Mara with fixed build settings, and 100 of them are numbered steps that change production code. Its [README](https://github.com/convesoft/mara/blob/playground/ripple-replay/playground/README.md) lists the commands.

```sh
dev build && export PATH="$PWD/target/debug:$PATH" &&
git -C ~/Work/github.com/convesoft/mara-playground worktree add --detach "$DIR" &&   # a new absolute path
cd "$DIR" && dev setup &&
dev step 90 before && dev baseline &&   # collect with the build under test
dev step 90 && dev select               # then `dev test -- --no-fail-fast` shows all that fails
```

- For a change to collection, the baseline, or selection, compare the build of `origin/main` with yours on steps that exercise it. Record the steps, both commits of Ripple, the selected tests, and the times in the issue. Collect a baseline with each build, because Ripple refuses the baseline of another build.
- The commits of the steps mostly pass their tests. To look for tests that a selection leaves out, break code on purpose or extend `reference_selection`.
- One central clone per machine provides the builds. If it is missing, create it once: `git clone --branch playground/ripple-replay git@github.com:convesoft/mara.git ~/Work/github.com/convesoft/mara-playground`, then run `dev setup` and `dev test` there. `dev setup` in a worktree copies its builds. Run it right after you add the worktree.
- Do not work in the central clone. Give each agent a worktree, and remove yours when done.
- Never merge the branch or commit to it. If the playground lacks something, file an issue.
- It leaves out `mara::hosts`, `mara::performance`, and Mara's own CI profiles and Nx tasks. Use a disposable copy of Mara for work on those.

## Work & intent tracking

### Issues

- Track non-trivial work in `.zban/` with zban MCP, falling back to the CLI. Give each issue one outcome and name the Mara IDs it implements.
- Skip issues tagged `maintainer` or `deferred`. Get maintainer approval for product decisions: scope, user-visible behavior, the contract of a released format, data safety, and security requirements. The lead decides the rest and reports it, including wording of accepted items that follows an approved decision and format changes before the first release.
- When approval is pending, file the question and your recommendation in a blocking issue tagged `maintainer`. Return your issue to `todo` and continue with other work.
- Before closing, record what changed, the proof command and verdict, and approaches you ruled out. Link deferred work with `--discovered-from`.

### Mara

- Read and edit `docs/` with Mara MCP. Use the CLI where a skill names a command. [package.json](package.json) pins the Mara release that validates this project, and `pnpm mara` runs it. An installed Mara must be `0.4.1-rc.3` or newer.
- Before editing, run `mara query view file-grounding --input path=<repo-relative-path>`. If empty, try the parent directory and `mara search <term>`. For a known ID, use `mara query view grounding --id <ID>`. Read each item with `mara get <ID>`.
- Keep goals, requirements, decisions, and risks in `docs/**/*.mara.md`. List every page in the index. Link to the docs from the README, this guide, and issues.
- Track open questions as bullets under `## Open questions` on the topic page. Remove each bullet when settled.
- Before writing production code, record new or changed goals, requirements, and decisions. Mark agreed goals and decisions without `Enforcement` as Accepted.
- Start every new requirement in Draft. Do the same for decisions with `Enforcement`. Once the checks pass, mark the item Accepted before validation. Preserve Accepted status when editing an item with maintainer approval.
- Preserve `@mara` markers. Only comments in `crates/**/*.rs` and in the `src` and `tests` directories of `packages/ripple` count. Use `@mara implements <ID>` for production code, `@mara enforces <ID>` for structural checks, and `@mara verifies <ID>` for tests.
- For each Accepted requirement and each Accepted decision with `Enforcement`, provide `@mara enforces` or `@mara verifies`. Structural enforcement requires `@mara enforces`. An `@mara implements` marker alone provides no proof.
- Report missing proof to the maintainer. Never lower acceptance or invent a waiver. A [waiver](.mara/rules/invariants.dl) requires maintainer approval, an Accepted risk with `Kind: verification-gap` that threatens the item, and a separate Accepted decision that accepts the risk.
- Keep the schema, rules, and configuration in `.mara/` aligned with the shipped lean template except for the indexed code languages.

## Git & hand-in

- Use one branch and worktree per zban issue. Start independent work from the latest `origin/main`.
- Commit a verified change as one logical commit. Stage only intended files, including the zban issue and any archive move.
- Use Conventional Commits without scopes or `Co-Authored-By` trailers. Use `<type>: <description>` or `<type>!: <description>` for a breaking change. Types are `feat`, `fix`, `docs`, `refactor`, `perf`, `test`, `build`, `ci`, and `chore`.
- Never amend, force-push, push to `main`, or bypass required checks. Only the maintainer publishes to crates.io or npm.
- Use writable, disk-backed `$TMPDIR`. Otherwise run `mkdir -p -m 700 "$HOME/.tmp"` and `export TMPDIR="$HOME/.tmp"`. Create scratch space with `mktemp -d "$TMPDIR/agent.XXXXXXXX"`. Prefer `$XDG_RUNTIME_DIR` for sockets. Remove only your own temporary files.

### Pull requests

For approved work, you may push the issue branch, open a PR, and enable auto-merge without another prompt. Honor requests to stop at a draft, review, or local change.

1. Run `dev checks`. Open a PR to `main` with a Conventional Commit title. Use the [template](.github/pull_request_template.md) to record the change, verification, Mara IDs, and zban issue.
2. Have another agent or the lead review the pushed commit against the issue and its Mara items. Use `$increment` to choose the review. Treat `.github/workflows/` as sensitive. Exempt: a pull request that changes only `.zban/`, unless it adds an issue or changes the scope of one.
3. Address findings and resolve review conversations. Enable squash auto-merge for the reviewed commit. If [Ripple checks](.github/workflows/ci.yml) already passed, squash-merge it directly. Disable auto-merge before pushing edits, then repeat the checks. The lead reads a fix that stays within the findings. Get another independent review when it changes the risk or goes beyond them.
4. Follow the PR through merge and check the CI run on `main`. If the combined changes break `main`, prioritize a fix or revert through a new PR.

## Delegation

Use these defaults unless the user specifies a model or reasoning level. Check the names and levels against `orchestrator_capabilities`.

| Child | Provider and model | Reasoning level |
| --- | --- | --- |
| Worker | Claude `claude-opus-5-6` | `medium` |
| Reviewer | Codex `gpt-6.3-astra` | `high` |
| Explorer (read-only) | Claude `claude-sonnet-5-6` | `low` |
| Second opinion or judge | Antigravity `gemini-4-neon` | `high` |
| Fallback | Claude `claude-fable-5-2` | `medium` |

For second opinions and judges, try the second opinion row, then the reviewer, then the fallback. Follow `$increment` for eligibility. Keep those three models distinct and use different vendors for the second opinion and reviewer.

Worktree delegates start at the parent's committed `HEAD`. Merge shared prerequisites and fast-forward the parent to `origin/main` before dispatch.

Give each parallel agent a distinct issue and a dedicated worktree. Each agent opens its own PR and returns the URL, commit, and check status. The lead coordinates review and follows each PR through merge. Keep dependent work in order.

## Repo invariants & sharp edges

- Preserve user data, including any stored baseline, on failure. Report the cause and how to recover.
- Version each public or persisted format independently, starting at 1. Treat anything another program reads as public, including reports, exit statuses, and databases.
- Keep `README.md` within 60 lines and `AGENTS.md` within 120 lines.
