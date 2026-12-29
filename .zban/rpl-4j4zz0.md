---
title: Verify the replacement in Mara and nx-rust on both Linux architectures
status: in-progress
type: task
parent: rpl-9ybw0t
blocked_by:
  - rpl-pz6m52
created_at: 2026-12-24T21:49:14Z
---

Prove that a local developer and CI can use the packaged tools on Linux x86-64 and ARM64. Use disposable copies of both consumers. The [Mara measurements](../docs/background.mara.md) identify representative edits and gaps. Test counts can change as the suite grows.

See [ADR-FIRST-RELEASE](../docs/index.mara.md), [REQ-PLATFORMS, REQ-NODE-API, REQ-SELECTION-REPORT](../docs/interface.mara.md), [ADR-REFRESH-POINT, REQ-BASELINE-IDENTITY, REQ-REFRESH-OUTCOME](../docs/baseline.mara.md).

- [ ] Collect in a main checkout and copy the snapshot to a worktree. Repeat the nightly collection and pull request flow on each architecture. Exercise the actual nextest profiles.
- [x] Compare the selected tests with full runs for narrow CLI edits, shared code, host inputs, killed children, and the restrictive umask case. Record omissions, extra selections, and collection cost.
- [x] Exercise nx-rust task hashing and a baseline replacement at the same commit. Preserve dependent suites, opt-outs, per-crate JUnit reports, and separate doctests.
- [x] Demonstrate the workflow without reading SQLite, matching diagnostics, or supplying a compiler wrapper. Report any remaining consumer changes before rollout.

- [x] Reproduce both [Mara failures](../docs/background.mara.md) on the packaged tools. After a manifest change and refresh, a narrow edit must avoid rerunning the whole crate because of the earlier change.
- [x] Apply [ADR-EXACT-EXECUTION and REQ-EXECUTED-SET](../docs/collection.mara.md) to a differential collection under `ci-affected`. Compare the plan with the independent nextest report by identity. Require the performance binary to stay excluded and reject a mismatched report without publishing.

## Evidence of 2026-12-25

Measured with a stripped release build of 2f94a2a, packed with `pack.mjs` and installed from the tarballs. The consumers were disposable copies of Mara at 10968159 and nx-rust at a86dc40. Defects: rpl-yn27zm, rpl-a2tk9x, rpl-hpkbb3, rpl-x5vw0q.

### Mara on x86-64, profile `ci-affected`

- `collect --full` passed 1,007 tests and stored 496 with gaps. 493 come from `thread_local!` (rpl-yn27zm). The other three, and three of those 493, lost a child's profile.
- The copied baseline was `usable` in a second clone and in a Git worktree. `status` took 0.15 s.
- Each edit below made the function panic, or broke the host file, and a full run named the tests that fail. "Selected" leaves out tests that only a gap selected.

| Edit | Failed in the full run | Selected | Omitted |
| --- | --- | --- | --- |
| `schema_list` in `cli/read.rs` | 16 | 78 | 0 |
| `item_line` in `cli/read.rs` | 248 | 263 | 0 |
| `rename` in `mara-engine/src/relink.rs` | 31 | 48 | 0 |
| `packages/mara-browser/output-limit.js`, full run of `mara::hosts` only | 7 | 10 | 0 |
| The code of `daemon-lost` in `cli/client.rs`, changed and not panicking | 8 | 25 | 0 |

- With the gaps, these edits select 498 to 547 of 1,007 tests. Without them, the extra tests come from the path rules (18) and from closures in constants (52, rpl-x5vw0q).
- Umask: the child under `umask 0777` keeps its coverage, in Mara and in a fixture.
- Killed children: a test whose child dies by a signal has no gap, and an edit to code that only this child runs omits the test. That is [RISK-LOST-CHILD](../docs/collection.mara.md). A name rule selects it, so Mara keeps its rule.
- Both Mara failures: a commit changed a comment in `Cargo.toml`, `programs.test.ts`, and one CLI function. `Cargo.toml` was `harmless`, and `collect --diff` ran 516 tests and retained 491. The next narrow edit named only its own file. In a fixture, a refresh that reran only a known gap returned `unchanged-coverage`.
- Plan against nextest's JUnit report by identity: 1,007 of 1,007 for the full collection and 516 of 516 for the refresh, without `mara::performance`.
- Mismatch: in a fixture, a stand-in for `cargo-nextest` ran a namesake in place of a planned test. `collect --diff` refused with `missing-results`, named both tests, and left the file unchanged byte for byte. `run` reported an `error`.
- Cost: one full collection took 66 s with warm builds. One plain full run took 66 s, at another time and under other load. This is no comparison. Five alternating pairs were prepared, but the machine was never free for an exclusive run.

### nx-rust on x86-64 and on emulated ARM64

A script called the Node API on nx-rust's `affected-tests` fixture. All 23 steps but one passed on both. The failing one is rpl-a2tk9x. [task-runner.test.ts](../packages/ripple/tests/task-runner.test.ts) repeats the core on a fixture of its own.

- The identity in the key stays the same for equal evidence and changes when a collection with another feature replaces the baseline at the same commit.
- One `selectSync` found the tests of the changed crate and of its dependants, including one that only starts a program. The caller added the suite of an opted-out crate and ran nextest with its own report, which held the planned cases of each crate. Doctests ran separately.
- Nx itself did not run, and the plugin was not changed.

### ARM64

qemu user emulation in a Debian 12 container. The build took 9 min and the script 4 min 44 s. `collect --full`, `collect --diff`, `select`, `run`, `status`, a copied baseline, and the Node API gave the results of x86-64. An x86-64 baseline was `incompatible` by `collector-build`, `toolchain`, and `target`.

Emulation does not prove timing, signal and process behavior on a real kernel, or Mara's suite. Mara did not run on ARM64.

### Consumer changes before a rollout

Mara:

- Replace the `affected` rules with `[workspace.metadata.ripple]`: `version = 1`, `paths` for `globs`, `environment = ["TMPDIR"]`, and the `runtime` and `built` files below. Both existing rules work unchanged otherwise.
- Add rules for paths outside the crates. Each of the last 80 commits touches one, and `.zban/` alone makes the full suite run. `filterset = "none()"` for `.zban/**`, `.github/**`, and `*.md` worked. Decide the tests for `docs/**`, `scripts/**`, and `packages/**`.
- Declare Soufflé with `runtime = ["target/souffle-2.5/souffle"]` and the addon with `built = ["target/debug/libmara_node.so"]`. Ripple links both, so `coverage-artifacts.sh` can go. A rebuilt or missing addon leaves the baseline usable (rpl-09yf6x), and Mara's rule for `mara::hosts` selects its tests.
- Build the addon before a collection. Otherwise the baseline describes tests that did not find it.
- Add these two rules, since the other rules of Mara keep an edit to an included file from selecting the tests that compile it (rpl-snqvxm):

  ```toml
  [[workspace.metadata.ripple.rule]]
  paths = ["crates/mara/src/*.md", "crates/mara/src/*.toml"]
  filterset = "rdeps(=mara)"

  [[workspace.metadata.ripple.rule]]
  paths = ["crates/docs-checks/tests/fixtures/*.md"]
  filterset = "package(=docs-checks)"
  ```

- Optional: add `crates/workspace-hack/Cargo.toml` and `crates/workspace-hack/.gitattributes` to the `none()` rule. A comment there then selects 6 tests instead of 1,007. A changed dependency still needs the full suite.
- Do not track the addon in Git. A tracked file is an input wherever it lies.
- Use the same `NEXTEST_PROFILE`, `TMPDIR`, and `CARGO_PROFILE_DEV_DEBUG` to collect and to select.
- In `coverage.yml` and `refresh-coverage-baseline.sh`, read `outcome` and `result` in place of the messages and the summary. Cache one file, `target/ripple/baseline.sqlite`, and copy only that in `copy-coverage-baseline.sh`. Rewrite `check-coverage-selection.sh`.

nx-rust:

- Take the identity from `statusSync` for the test mode key, in place of `node:sqlite`, the context record, and the `-wal` checks.
- Select once with the arguments of the collection, such as `--workspace`. A request with `-p` is `incompatible` by `packages`, so narrow with `-E`. This builds the tests of the whole workspace even for one crate.
- Run nextest with the selected identities and the plugin's report. `run()` also works with a report path of its own for each run.
- After `unbounded-change`, the report has no `tests`. The plugin runs full suites, or the workspace declares a rule for the paths that Nx assigns to a crate.
- Drop the wrapper of `skipDependencyCoverage`, the option `executableCoverage`, the database digest, and the matching of messages.

Packages: an executable built on this machine needs glibc 2.39, and Mara's runners have 2.35 (Ubuntu 22.04). The Debian 12 build for ARM64 needs 2.34. rpl-j87jm5 chooses the version.

## Handoff (2026-12-29T18:25:20Z)

- Paused on 2026-12-26 at the maintainer's request, in wave 1 of the known misses. Goal: `cargo ripple select` leaves out no affected test in the cases Ripple already knows it misses, and Ripple is verified in Mara and nx-rust so they can switch from cargo-affected.
- Changed since the pause, checked on 2026-12-29: resume after the epic rpl-n4trbd, or before its rpl-699fr0 if the maintainer approves that. CI passed on the pushed heads of 58 to 62, against the older `main`. The worktrees of this round are gone, so create new ones from the branches named below. Those branches lack `dev.toml`: merge `main` into each first, then run `dev setup` there once. Commands now run through `dev`, such as `dev checks`. Use the playground (rpl-v918n6) for trials on Mara, but disposable copies for the open task of this issue.
- First action on resume: check that the heads below still hold, then finish the fix round of pull request 58, whose code is committed locally. The local commits cf0a78e and 1ffe17e exist only on the maintainer's machine. Delete no local branch before its work is merged.
- 58 (rpl-f2xs4w, setup script order), pushed head e3c8528, CI passed. The review said Fix first: digests rely on serde_json sorting keys, and the feature preserve_order of any crate turns that off. The fix and its unit test are commit cf0a78e on the local branch `fix/stable-key-order-2`, not pushed. Left to do: the before and after reproduction with `--features=serde_json/preserve_order`, `dev checks`, push to `fix/setup-script-order`.
- 59 (rpl-d90dkr, libraries that build scripts and procedural macros call), head 3904eda. The review confirmed the fix and had one finding, build dependencies of a package without a build script. 3904eda fixes it, and the lead read that diff and accepts it. Merge by squash once CI passed on the current `main`.
- 60 (rpl-1b88wc, Rust files that another package compiles, database format 4), pushed head 5e027ba, CI passed. The review said Fix first: a tracked file below Cargo's output directory loses its compiling packages. `main` has this too. An unfinished fix is commit 1ffe17e on the local branch `fix/tracked-output-inputs`, not pushed. Its new test in `included_sources.rs` is wrong, because `collect --diff` rightly refuses while the relinked constant fails a test. The worker still wanted to check the sentence on links in ADR-COLLECTION-INPUTS. No checks ran.
- 61 (rpl-zwftwa, `#[track_caller]`), head eeb3bcd, CI passed. The review said Fix first with five missed calls and one needless selection in `items/names.rs`. A variable of the same name hides a function used as a value. `as/* comment */` escapes the search for renames. A const expression in the generics hides the receiver. A return type `fn()` hides the name of a function with an inner attribute. Identifiers that differ only by Unicode normalization do not match. An unused import inside a function counts as a use. The fix round had no edits yet. Ruling: read declarations, receivers and `use` trees from the syntax tree of syn, scan tokens only in macro bodies and in files that do not parse, and count a name in doubt. Then review again, because this goes beyond the findings.
- 62 (rpl-5pmrm6, variables that build scripts name, stored as `build-env:<name>`), head c0fc7c5, CI passed. The review was stopped early without a verdict, so start it again. It must also judge the two existing tests that changed, `selection_report.rs` and `packages/ripple/tests/support.ts`.
- The full briefs and findings are in the delegate threads of the lead's thread, titled "Fix round PR ..." and "Review PR ...".
- 59 and 60 conflict in `selection.rs` and in ADR-CHANGE-EFFECTS. Whoever updates the second must also close a gap that neither covers: a library that a build script or procedural macro calls compiles a Rust file of a third package. `LocalPackages::calling` looks only at the package nearest above the file, so it must also start from the packages in `compiled`. The review of 59 reproduced this. Give it a test.
- Rulings of this round: a changed variable of a build script makes the baseline incompatible. `#[track_caller]` functions of the standard library and of external crates stay a documented limit. An edit to a package that enters through `[patch]`, `[replace]` or `paths` may select every local package until rpl-achwez.
- Next, wave 2: rpl-xa88h9 and rpl-1zfnmr after 60, rpl-2q5gf8 after 61. For rpl-2q5gf8, count a macro imported from an external crate under the name of a standard one as unknown, except for `pretty_assertions`. For rpl-1zfnmr, count only Rust files that no crate compiled. A script that names some paths and reads another stays a documented limit.
- Then two new known misses that this round filed: rpl-r45g29 (`?`, `into()` and operators that call a `#[track_caller]` method) and rpl-cebm7m (variables that build scripts of dependencies name). Then rpl-bsvv8r, rpl-0y4z4e, rpl-e89dz1, rpl-3vse6e. Then the open task of this issue. rpl-achwez and rpl-d4qs3r are new, low priority, and cost only time. These four new issues exist only on the pull request branches until those merge.
- Working mode set by the maintainer: the lead decides merges, wording, triage and reviewers and reports them. Ask only for product decisions (user-visible behavior, the contract of a released format, scope) or crucial ones (data safety, security, irreversible steps). Report progress by waves. One worker per issue in its own worktree, an independent Codex review of each pushed commit, a fresh worker per fix round, one squash merge at a time once the review says Merge and CI passed, then the CI run on `main`. Write `pnpm nx`, `pnpm mara` and `pnpm zban`, never `pnpm exec`. Never change, build in or push to the clones of Mara and nx-rust.
- No pull request is watched and no schedule exists.
- Mara's configuration for Ripple, as measured in the sections above (read them before changing it): `version = 1`, `environment = ["TMPDIR"]`, `runtime = ["target/souffle-2.5/souffle"]`, `built = ["target/debug/libmara_node.so"]`, both rules Mara already has (the host-test rule and the rule for tests whose child is killed, which RISK-LOST-CHILD needs), and a `none()` rule that lists `.agents/**`, `docs/*.md`, `AGENTS.md`, `CLAUDE.md`, `README.md`, `SECURITY.md`, `.zban/**`, `.github/**`. A plain `*.md` there silences a fixture and omits 2 failing tests. Leaving out `environment` or the killed-child rule can leave affected tests out.
- Left to the maintainer: rpl-j87jm5 and rpl-18rrta (publishing, licences, glibc floor 2.39 against 2.35 on Mara's runners). Deferred to the release: rpl-4328zz (ARM64 job in CI) and rpl-kny43c (stored baselines of released formats). REQ-PLATFORMS stays Draft until then.
- Limits accepted earlier: a change that removes a check on purpose is blocked by the gate and needs the maintainer; a stale local `origin/main` can pass the comparison locally; `pnpm run checks` skips the Nx cache; after a retargeted symbolic link `run` behaves like plain Cargo (rpl-hbg3wv).

## Evidence of 2026-12-25, after #38, #39 and #41

Measured with a stripped release build of 82e5380, packed with `pack.mjs` and installed from the tarballs. The consumer was a disposable copy of Mara at 10968159 on x86-64, with `NEXTEST_PROFILE=ci-affected`, `CARGO_PROFILE_DEV_DEBUG=0`, `CARGO_INCREMENTAL=0`, and `NEXTEST_TEST_THREADS=48` (30 during the edits). The Node addon and the browser package were built in the copy. Soufflé came from Mara's `target/`. Every command ended with `-- --workspace --locked`. nx-rust and ARM64 were not repeated.

Verdict: selection is ready for Mara and omits nothing in these edits. The rollout is not, because of rpl-09yf6x: a rebuilt Node addon makes the baseline incompatible.

| `cargo ripple` | 2f94a2a | 82e5380 |
| --- | --- | --- |
| `collect --full`: tests passed | 1,007 | 1,007 |
| Tests stored with a gap | 496 | 6 |
| Of these, `unresolved-source` | 493 | 0 |
| Of these, a lost child profile (`lost-hits`) | 6, three of them also `unresolved-source` | 6 |
| `select` on the unchanged tree | not recorded | 6, all by `coverage-gap` |

- Configuration: `runtime = ["target/souffle-2.5/souffle", "target/debug/libmara_node.so"]` was enough for the collection to pass. Nothing was linked by hand. Mara needed no other new declaration.
- Without the declaration of the addon, `mara::hosts` `library_daemon` and `library_parity` fail and the collection stores nothing.
- For rpl-k2xk42: no test keeps a gap because it started a program of another package. The stored programs show no test that ran one, and 630 tests that ran `mara` from its own package. Every other condition of ADR-BASELINE-VALUE also accounts for 0 gaps. This covers `ci-affected`, which leaves out `mara::performance`.

### The five edits

The edits are those of the first evidence: a panic at the start of the function, `throw` in the host file, and another text for `daemon-lost`. "Failed" comes from `cargo nextest run --workspace --locked --no-fail-fast` with a JUnit report, for the host file with `-E 'binary_id(=mara::hosts)'`. "Selected" is `select --json`, without the tests that only a gap selected.

| Edit | Failed | Selected | Total with gaps | Total before | Omitted |
| --- | --- | --- | --- | --- | --- |
| `schema_list` in `cli/read.rs` | 16 | 78 | 83 | 516 | 0 |
| `item_line` in `cli/read.rs` | 248 | 263 | 266 | within 498 to 547 | 0 |
| `rename` in `mara-engine/src/relink.rs` | 31 | 48 | 52 | within 498 to 547 | 0 |
| `packages/mara-browser/output-limit.js` | 7 | 10 | 16 | within 498 to 547 | 0 |
| The code of `daemon-lost` in `cli/client.rs` | 8 | 25 | 31 | within 498 to 547 | 0 |

No failing test was selected only through a gap. The addon was not rebuilt between the collection and these selections. With a rebuilt addon, the first edit gives `full-suite`.

### A line shift above `thread_local!`

One blank line directly above the macro, then `select`:

| File | Selected |
| --- | --- |
| `crates/mara/src/caller.rs` | 782 of 1,007, every test of `mara` and its dependents |
| `crates/mara-engine/src/relink/tests.rs` | 1,007 of 1,007 |
| `crates/mara/src/cli/read.rs`, no `thread_local!`, line 1 | 24, by the path rules and gaps |

Six files of the crates outside the integration tests have the macro. One of the last 80 commits up to 10968159 touches any of them, and 21 touch a Rust file under `crates/`.

### Refresh

One commit changed a comment in `Cargo.toml`, `programs.test.ts`, and `schema_list`. `collect --diff` planned 83 tests, ran 83, retained 924, and removed 0. The unchanged tree then selected the 6 tests with a gap. An edit to `schema_get` selected 79, 74 without gaps, and named only `cli/read.rs`.

### Another report path for each run

With that edit, `cargo ripple run --json` ran twice with `--tool-config-file nx-rust:<file>`, each file with its own JUnit path. Both runs were compatible, ran 79 tests, and wrote 79 cases to their own report.

### Cost

Alternating pairs of `collect --full` and `cargo nextest run --workspace --locked --no-fail-fast`, warm builds, wall time in seconds. Each run held `berth --exclusive`. The machine was not idle: other processes kept the load average between 8 and 40 on 32 threads.

| Pair | 1 | 2 | 3 | 4 | 5 | 6 | Median |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `collect --full` | 60.3 | 60.4 | 62.4 | 60.2 | 72.6 | 64.9 | 61.4 |
| Plain run | 49.7 | 49.7 | 50.0 | 50.0 | 51.4 | 49.9 | 49.9 |

The selections of the addon check overlapped pair 5, so pair 6 was added. The median difference within a pair is 11.6 s. A cold instrumented build is not included.

### Not measured

- A real ARM64 machine, and Mara's default profile, which local work uses.
- Mara's workflow files and nx-rust's plugin with Ripple in them.
- The umask case and the signal cases of the fixture. The first evidence covers them at 2f94a2a.

## Evidence of 2026-12-26, after #45 and #46

Measured with stripped release builds of 43370f4 and c4a3343. `pack.mjs` packed the executables, and each ran from its unpacked tarball. The consumers were disposable copies of Mara at 10968159 on x86-64, one with its own baseline for each build. The environment was that of the last run: `NEXTEST_PROFILE=ci-affected`, `CARGO_PROFILE_DEV_DEBUG=0`, `CARGO_INCREMENTAL=0`, `NEXTEST_TEST_THREADS=48` (30 for the full runs with an edit). The configuration was `runtime` for Soufflé, `built` for the addon, `environment = ["TMPDIR"]`, both rules of Mara, and a `none()` rule for `.zban/**`, `.github/**`, and `*.md`. Every command ended with `-- --workspace --locked`.

Verdict: #45 and #46 change no selection of the five edits, and none of them omits a test. New edits to files that Mara compiles as text do omit failing tests, on both builds (rpl-snqvxm). Two more rules in Mara close that.

| `cargo ripple` | c4a3343 | 43370f4 |
| --- | --- | --- |
| `collect --full --json`: tests passed | 1,007 | 1,007 |
| Tests stored with a gap, all `lost-hits` | 6 | 6 |
| Database format | 1 | 2 |
| `select --json` on the unchanged tree | 6 | the same 6 |

### The five edits

"Failed" comes from `cargo nextest run --workspace --locked --no-fail-fast` with a JUnit report, for the host file with `-E 'binary_id(=mara::hosts)'`. "Selected" is `select --json`, with the tests that only a gap selects. Both builds name the same tests, so no total grew.

| Edit | Failed | Selected at c4a3343 | Selected at 43370f4 | Omitted |
| --- | --- | --- | --- | --- |
| `schema_list` in `cli/read.rs` | 16 | 83 | 83 | 0 |
| `item_line` in `cli/read.rs` | 248 | 266 | 266 | 0 |
| `rename` in `mara-engine/src/relink.rs` | 31 | 52 | 52 | 0 |
| `packages/mara-browser/output-limit.js` | 7 | 16 | 16 | 0 |
| The code of `daemon-lost` in `cli/client.rs` | 8 | 31 | 31 | 0 |

### `workspace-hack`

Its `build.rs` is `fn main() {}` and names nothing. The baseline records it as a script that names no path, so any change to a file of the package that is not Rust selects the package and its dependents, which is all of Mara. It is the only build script that the baseline holds.

| Edit, then `select --json` | c4a3343 | 43370f4 |
| --- | --- | --- |
| A comment added to `crates/workspace-hack/Cargo.toml` | 6 | 1,007, by `compile-time` |
| A comment added to its `.gitattributes` | 1,007, by `unexplained` | 1,007, also by `compile-time` |
| A new file `notes.txt` in it | 1,007, by `unexplained` | 1,007, also by `compile-time` |
| A new file `README.md` in it, which `*.md` with `none()` matches | 6 | 6 |
| One feature removed from its `Cargo.toml` | not measured | `no-safe-selection`, since `manifests` differs |
| A comment added to `crates/mara/Cargo.toml` or to the root `Cargo.toml` | 6 | 6 |
| One line added to `schema_list`, committed | not measured | 83 |

Only the first row grew. It is no everyday edit: `cargo hakari` generates the file, one of the last 80 commits touches it, and a change to its dependencies needs the full suite anyway.

### Files that a crate includes

The table `compiled` holds 23 files. The package around each file is the only one that compiles it, so #45 adds no package here.

- `docs-checks`: `config.toml`, `engineering.json`, `items.md`, and `schema.toml` in `tests/fixtures/`.
- `mara-engine`: `tests/programs/trial/mara.dl`.
- `mara`, in `src/cli/`: `code/catalog.toml`, `guide.md`, and `results/reporters.toml`.
- `mara`, in `templates/`: `config.toml` and `schema.toml` of `empty`, `engineering`, and `lean`; the rules `knowledge.dl`, `readiness.dl`, and `risk-matrix.dl` of `engineering`; the rules `changes.dl`, `grounding.dl`, `invariants.dl`, and `results.dl` of `lean`.
- `mara`, in `tests/fixtures/grammars/`: `rust/tree-sitter-rust.wasm` and `shell/tree-sitter-bash.wasm`.

The last 80 commits edit `catalog.toml` three times and `changes.dl` twice, more than any other of these files.

| Edit | Failed | Selected at c4a3343 | Selected at 43370f4 | Omitted | Selected with the new rules | Omitted then |
| --- | --- | --- | --- | --- | --- | --- |
| A comment in `lean/rules/changes.dl` | not run | 782 | 782 | not known | not run | not known |
| A comment in `code/catalog.toml` | not run | 24 | 24 | not known | not run | not known |
| `[languages.rust]` renamed in `code/catalog.toml` | 10 | not run | 24 | 10 | 782 | 0 |
| The first heading of `guide.md` | 2 | 24 | 24 | 2 | 782 | 0 |
| `results/reporters.toml` emptied | 17 | not run | 24 | 17 | 782 | 0 |
| `items.md` of `docs-checks` emptied | 2 | 6 | 6 | 2 | 17 | 0 |

An existing rule matches each of the last five and so replaces the widening to the package. rpl-snqvxm has a minimal reproduction, which both builds fail.

With the new rules, `schema_list` still selects 83 tests and an edit to `docs/distribution.mara.md` still selects 6. In return, each edit to `catalog.toml`, `guide.md`, or `reporters.toml` selects 782 of 1,007 tests, as an edit to a template does already.

### Refresh

One commit added a line to `schema_list`. `collect --diff --json` ran 83 tests, retained 924, and removed 0, with 6 gaps. The unchanged tree then selected 6. A panic in `schema_get` selected 79, 74 without gaps, and `cli/read.rs` was the only changed file.

### Cost

Single runs with warm builds, one after the other: `collect --full` took 83.5 s and a plain `cargo nextest run --workspace --locked --no-fail-fast` took 95.6 s. The tests alone took 60.8 s and 95.3 s. These numbers are not comparable with each other or with the last run. Other processes used the machine, and the load average rose from 7 to 61 on 32 threads.

### Not measured

- ARM64, nx-rust, Mara's default profile, and Mara's workflow files.
- A time for either command on a quiet machine.
- A full run after an edit to a template or to the other included files.

## Evidence of 2026-12-26, after #49

Every number under "d9bb3fd" was measured in this run. Those under "43370f4" come from the section above.

Measured with an unstripped debug build of d9bb3fd, called directly and not packed. The consumer was a disposable copy of Mara at 10968159 on x86-64, with the environment of the last run: `NEXTEST_PROFILE=ci-affected`, `CARGO_PROFILE_DEV_DEBUG=0`, `CARGO_INCREMENTAL=0`, `NEXTEST_TEST_THREADS=48` (30 for the full runs). The configuration was that of the last run too, without the two additional rules for included files: `runtime` for Soufflé, `built` for the addon, `environment = ["TMPDIR"]`, both rules of Mara, and `none()` for `.zban/**`, `.github/**`, and `*.md`. The `none()` rule is our recommendation. Mara at 10968159 has only the other two.

Verdict: #49 fixes the omissions of rpl-snqvxm in Mara. Three of its four edits omit nothing. The `none()` rule silences the fourth, `items.md`, and `select` reports it. The five ordinary edits select as many tests as before and omit none.

`collect --full` passed 1,007 of 1,007 tests and stored 6 with a gap, all `lost-hits`. The unchanged tree selected those 6. A full run of the unchanged tree had no failure.

### The files that a path rule matches

"Selected" is `select --json` with the 6 tests that only a gap selects.

| Edit | Failed | Selected at 43370f4 | Omitted | Selected at d9bb3fd | Omitted | `silenced` |
| --- | --- | --- | --- | --- | --- | --- |
| `[languages.rust]` renamed in `code/catalog.toml` | 10 | 24 | 10 | 782 | 0 | Empty |
| The first heading of `guide.md` | 2 | 24 | 2 | 782 | 0 | Empty |
| `results/reporters.toml` emptied | 17 | 24 | 17 | 782 | 0 | Empty |
| `items.md` of `docs-checks` emptied | 2 | 6 | 2 | 6 | 2 | The file, by `workspace.metadata.ripple.rule[0]`, the `none()` rule |

The full run for `guide.md` had a third failure, `mara::hosts` `library_timing`, which `select` had also named. The event loop waited 278 ms against a limit of 200 ms while the machine was loaded. With the same edit and less load, the test passed alone.

### Whether Mara must narrow its rule

- `catalog.toml` and `reporters.toml`: no. Only rules that name tests match them.
- `guide.md`: no. The `none()` rule matches it, but so do both rules for `crates/mara/src/**`, which name tests.
- `items.md`: yes. Only the `none()` rule matches it. The rule must not match `crates/docs-checks/tests/fixtures/items.md`. A pattern cannot exclude a path, so replace `*.md` with the places of the documents:

  ```toml
  [[workspace.metadata.ripple.rule]]
  paths = [".zban/**", ".github/**", ".agents/**", "docs/*.md", "AGENTS.md", "CLAUDE.md", "README.md", "SECURITY.md"]
  filterset = "none()"
  ```

With this rule and the same baseline, the edit to `items.md` selects 17 tests, omits 0 of the 2 failing ones, and silences nothing. One line added to each of `README.md`, `docs/distribution.mara.md`, and `docs/template/index.mara.md` together still selects 6. The edit to `guide.md` still selects 782.

This replaces the two additional rules under "Consumer changes before a rollout". Mara needs neither.

### The five edits

| Edit | Failed | Selected at 43370f4 | Selected at d9bb3fd | Omitted |
| --- | --- | --- | --- | --- |
| `schema_list` in `cli/read.rs` | 16 | 83 | 83 | 0 |
| `item_line` in `cli/read.rs` | 248 | 266 | 266 | 0 |
| `rename` in `mara-engine/src/relink.rs` | 31 | 52 | 52 | 0 |
| `packages/mara-browser/output-limit.js`, full run of `mara::hosts` only | 7 | 16 | 16 | 0 |
| The code of `daemon-lost` in `cli/client.rs` | 8 | 31 | 31 | 0 |

The totals are equal. The names were not compared with the earlier run, whose reports no longer exist.

### Refresh

One commit added a line to `schema_list`. `collect --diff --json` ran 83 tests, retained 924, and removed 0, with 6 gaps. Afterwards `status` was `usable` and the unchanged tree selected 6. A panic in `schema_get` selected 79, 74 without gaps, and `cli/read.rs` was the only changed file.

### Not measured

ARM64, nx-rust, Mara's default profile, Mara's workflow files, the packed executable, and the cost on a quiet machine. The first open task needs the first four, so it stays open.
