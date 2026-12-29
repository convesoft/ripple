---
title: Investigate coverage from forcibly terminated children
status: done
type: task
parent: rpl-n4trbd
blocked_by:
  - rpl-v91569
  - rpl-f17z88
discovered_from: rpl-2p5mw3
created_at: 2026-12-24T21:49:14Z
closed_at: 2026-12-29T23:00:35Z
---

Proposal 5 would use continuous LLVM profiles to keep coverage when a child dies before flushing. Mara still needs explicit rules until the evidence justifies a change.

See [ADR-CANDIDATES](../../docs/product.mara.md), [RISK-LOST-CHILD](../../docs/collection.mara.md).

- Not needed: compare normal and continuous profiles for a controlled interruption on Linux x86-64 and ARM64.
- Not needed: check attribution and completeness against a normal exit. Report the cost and which cases still need rules.

## Added on 2026-12-25

The maintainer said on 2026-12-25, in a Mara thread, that Mara's signal tests are to be fixed in Ripple. The maintainer then agreed in rpl-v91569 to move this issue to `todo` with normal priority and to drop its `deferred` tag. It stays outside the first release. Proposal 5 in ADR-CANDIDATES and RISK-LOST-CHILD stay as written until this issue reports.

Mara has two kinds of test that depend on this. Eight tests end `mara` by a signal and are selected by a name rule. The host test `library_daemon` ends daemons with `SIGKILL`, so its processes write no profile.

rpl-63hwft is a draft that would check whether a Vitest worker that loads a `cdylib` in Node exits normally and writes a profile. If it runs and the worker is killed first, add that worker as a case to compare here.

## Added on 2026-12-29

The maintainer put this issue into the epic rpl-n4trbd as an investigation. It can run beside rpl-d7k4qh and rpl-q9az3t.

Rules select Mara's slow daemon and signal tests for every edit to the sources of the engine or the CLI. First find out what that costs.

- [x] Take the comparison table of rpl-f17z88 and its times for each test. For steps whose change does not affect these tests, find out how much longer the selection takes with them than without them. Tests run in parallel, so a sum of their durations overstates that. Run a few steps both ways if the table does not settle it.
- [x] Measure `library_daemon` the same way in a disposable copy of Mara, because the commands of the playground leave out `mara::hosts`. Report it apart from the others.
- [x] If the cost is little, tell the maintainer and stop here. The two tasks at the top are then not needed.
- Not needed: otherwise do the two tasks at the top and bring the maintainer a recommendation before Ripple changes.

rpl-63hwft and rpl-8a2nde, on the Node addon, wait until after the first release. A Vitest worker is therefore no case to compare here.

## Cost of the rules, measured on 2026-12-29

**The cost is little.** On a 32-thread machine the rules for killed children add less than a second to a selected run. On Mara's CI, `library_daemon` adds an estimated 3 s to runs of 174 to 267 s. By the maintainer's rule the work stops here, and the two tasks at the top about continuous profiles are not needed. The lead told the maintainer on 2026-12-30.

### Daemon and signal tests

Wall times from the prototype of rpl-f17z88 (pull request 74, commit 939df04), not measured again. Each command ran alone.

| Step | Tests with the rules | Wall time | Tests without | Wall time |
| --- | --- | --- | --- | --- |
| 2 | 476 | 51.6, 51.6, 51.6 s | 474 | 51.6, 51.6, 51.8 s |
| 42 | 316 | 14.4 s | 298 | 14.2 s |
| 72 | 754 | 23.5 s | 750 | 23.4 s |
| 90 | 321 | 16.8, 16.9, 16.7 s | 313 | 16.7, 16.5, 16.1 s |

Run by run, the selection without the rules was at most 0.6 s shorter. At step 42 it also leaves out 11 tests of `docs-checks`, which other path rules select, so the rules for killed children cost at most the difference shown there.

### `library_daemon`

Measured in a disposable copy of Mara at 922eb80b, with debug builds, nextest's default profile and `dev exec --exclusive`. The selection is the 445 tests that cargo-affected chose on CI for Mara's pull request 410 (job 160529846035), a change to one source file of the CLI and to tests. It holds all ten tests of `mara::hosts`. All tests passed in every run.

| Run | `library_daemon` alone | Selection with it (445 tests) | Selection without it (444 tests) | Difference |
| --- | --- | --- | --- | --- |
| 1 | 6.92 s | 28.53 s | 28.16 s | 0.37 s |
| 2 | 6.94 s | 28.31 s | 28.34 s | -0.03 s |
| 3 | 6.92 s | 28.18 s | 28.14 s | 0.05 s |

The test takes 8.4 to 8.7 s inside the selection, but other tests set the length of the run: `browser_limits` and `library_parity` take 18 to 20 s and end last.

**On CI** only four tests of this kind run at once. In eight affected runs on x64 from 2026-12-26, `library_daemon` took 11.1 to 13.7 s of runs of 174 to 267 s. Replaying the logged durations with the slots of the profile `ci-affected` gives the logged length within 2%, and 2.8 to 3.4 s less without the test. That is an estimate from logs, not a measured run.

### When the test is selected

- Mara's first rule for cargo-affected in `Cargo.toml` selects the whole binary `mara::hosts` for a change to the engine, the CLI, the addon, the WebAssembly module, the npm and browser packages and some configuration. `library_daemon` therefore always runs beside nine other host tests.
- Continuous profiles alone would not remove it from that rule. It also runs Mara in the Node addon, which is built without coverage (mara-ryb5rz).
- It needs the debug build of `mara`, the addon, the native Soufflé and Node, but no browser. The others in the selection need Chromium and the WebAssembly module.

### Not verified

- `library_daemon` in a selection made by Ripple. The selection comes from cargo-affected.
- A selection without the browser tests, where `library_daemon` could set the length of the run. The present rule never gives one.
- ARM64, and the measured effect on a CI runner.

Logs, filters and the timing script: `~/Work/local/experiments/2026-12-29-ripple-library-daemon-cost`.

## Summary of Changes

The rules that always select Mara's tests of killed children cost less than a second for each selected run on a 32-thread machine. The maintainer had asked to stop in that case, so continuous LLVM profiles were not tried and the rules stay. No code changed.

Look again if a selection without `browser_limits` and `library_parity` becomes possible, because `library_daemon` (6.9 s) could then set the length of the run, or if CI runs these tests in more of its short jobs.

Proof: the tables above. Logs, filters and the timing script are in `~/Work/local/experiments/2026-12-29-ripple-library-daemon-cost`.
