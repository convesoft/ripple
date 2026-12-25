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

## Handoff (2026-12-25T22:21:38Z)

- Measured on 82e5380, on branch `test/mara-repeat`. See the section "after #38, #39 and #41".
- Next: rpl-09yf6x. It needs a decision of the maintainer and blocks the rollout in Mara. Afterwards repeat an edit with a rebuilt addon.
- Open, box 1: Mara's nightly collection and pull request flow on a real ARM64 machine, and a collection under Mara's default profile.
- Rejected: leaving the addon out of `runtime`, since the host tests then fail in a collection. Building the addon again does not restore the baseline, since two builds of one commit differ.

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
