---
title: Investigate running the most relevant tests first
status: done
type: task
priority: low
parent: rpl-n4trbd
created_at: 2026-12-29T16:22:14Z
closed_at: 2026-12-29T21:54:38Z
---

A small selection still takes as long as its slowest test. In Mara, cargo-affected picked 11 to 13 % of the tests and saved little time, because tests of the daemon wait 10 s and more. If the tests most likely to fail ran first, a developer would see a failure sooner. Every selected test still runs.

- [x] Measure on seeded faults in the playground how long the first failure takes now, and with an order that prefers short tests and those that few other changes would select.
- [x] Find out how nextest can take an order. Its `priority` setting belongs to the configuration of the user, which Ripple copies and otherwise leaves alone.
- [x] Decide whether the gain is worth it, and ask the maintainer before changing the order that a user sees. The maintainer decided on 2026-12-29 to keep the order.

See [GOAL-FOCUSED-TESTS](../../docs/product.mara.md), [REQ-RUN-PLAN](../../docs/selection.mara.md) and [ADR-NEXTEST](../../docs/collection.mara.md).

## Results (2026-12-29)

**Recommendation: do not change the order now.** After an edit, about 7.5 s pass before any test starts. In half of the seeded faults, today's order then shows the first failure within 0.11 s. Running short tests first makes a passing full suite 9 s slower. Running tests that cover few functions first costs a passing full suite nothing measurable. It saves 1.1 s on average, but shows one of the faults 5 s later (both simulated). If the maintainer wants an order anyway, take that one.

### Setup

Ripple b69d31f, step 90 of the playground (1,015 tests), nextest 0.9.152, 32 threads. 17 faults, each a small edit inside one function, selected 20 to 665 tests. No test fails for two of them. A third makes tests hang, and is left out of the means. That leaves 14.

"Few functions first" sorts by the number of functions that the baseline says a test covers. Those are the tests that the fewest other changes would select. "Short first" needs durations, which the baseline does not store.

### Measured, each run alone on the machine

| Phase after an edit | Median | Runs |
| --- | --- | --- |
| Build of the tests | 3.4 to 4.2 s | 4 to 6 for each of 3 faults |
| `cargo ripple select` with that build | 3.2 to 3.3 s | 2 or 3 for each of 3 faults |

| Case | Today | Short first | Few functions first | Runs |
| --- | --- | --- | --- | --- |
| First failure, `region-status-table` (637 tests selected) | 8.3 s | 0.04 s | 0.04 s | 3 |
| First failure, `init-existing` (279) | 2.75 s | 0.02 s | not run | 5 |
| First failure, `gate-status` (133) | 0.02 s | 0.03 s | not run | 5 |
| First failure, `plan-uses-scan` (294) | 7.95 s | 13.0 s | not run | 5 |
| Whole suite, nothing fails | 23.8 s | 33.2 s | 24.0 s | 3 |
| `lexer-control`, 310 tests, nothing fails | 17.2 s | 23.4 s | 18.4 s | 1 |

First failures count from the start of the tests. The runs of one case differed by at most 0.25 s.

### Simulated for the 14 faults

| Order | First failure, median | Mean | Worst |
| --- | --- | --- | --- |
| Today | 0.11 s | 2.3 s | 9.2 s |
| Short first | 0.01 s | 1.2 s | 14.5 s |
| Few functions first | 0.01 s | 1.2 s | 14.6 s |
| Largest share of coverage in the changed file first | 0.01 s | 1.1 s | 13.3 s |
| Failing tests first (the limit) | 0.01 s | 0.65 s | 6.6 s |

With the 7.5 s before the tests, the mean wait falls from 9.8 to 8.7 s, and the median by 0.1 s. An order can remove at most 1.7 s of the mean, which is 17 %. Real runs of the four faults above were 0 to 1.5 s from the simulation.

- **Why today is good:** nextest sorts by package, binary and test. The unit tests of `mara` run early and find many faults. The 8.3 s come from a test of `mara::fix`, the 191st to finish of the 637 selected. A unit test of `mara-engine` catches the same fault within 0.04 s, but runs only after the 526 selected tests of `mara`.
- **Why short first is slow:** tests of up to 19 s start last, when little else is left to run beside them.
- **Why one fault gets worse:** its only failing test takes 5 to 7 s and covers much code, so both orders start it late.
- **End of the command:** nextest prints a failure at once, but by default waits for the running tests. In the simulation, the end after a failure falls from 9.1 s to 5.0 s with few functions first, and to 0.7 s with short first. `--max-fail=1:immediate` achieves this without a new order: `init-existing` ended after 2.7 s instead of 7.3 s (one run each). Ripple then reports the stopped tests as failed, which rpl-d2e86y tracks.
- **With 4 threads (hypothetical, simulated only):** the mean first failure falls from 19.0 to 6.6 s with few functions first. Two faults account for the whole gain. A passing selection takes about 51 s with either order. This is not Mara's CI: its profile `ci-affected` has 24 slots, gives an ordinary test 6 of them, and already runs up to 12 waiting tests first with one slot each.

### How nextest takes an order

From its [documentation](https://nexte.st/docs/configuration/test-priorities/), and checked with 0.9.152 where marked.

- `priority` is set in an override, from -100 to 100, with 0 as the default. Higher runs first. Nextest rejects 101 (checked). It exists since 0.9.91.
- Tests of equal priority run by package, binary and name (checked). Nextest does not promise this order. 201 levels are enough: the simulation gives about the same median and mean with 5, although single faults differ by up to 2.7 s.
- The first matching override that sets a priority wins. Ripple can pass its own in a `--tool-config-file`, as it does for the JUnit report, and leave the user's file alone.
- Such a file has to write to `profile.default`. Then a priority of the user always wins for its tests (checked). Under the active profile, it would override one that the user's profile inherits (checked).
- Both share one scale. A user's `priority = 1` would run after Ripple's 50, although the user meant it to run first. Ripple would have to leave the order alone if the configuration sets any priority. Mara's does.

### Uncertain

- The faults are chosen by hand, in one workspace and at one step. Package names decide how good today's order is, so another workspace can gain more or less.
- The simulation takes the durations of failing tests from runs under load. With durations of the clean run, today's mean and those of all orders are lower.
- Nothing was measured with 4 threads.

Scripts and raw data: `~/Work/local/experiments/2026-12-29-ripple-test-order`.

## Summary of Changes

The maintainer decided on 2026-12-29 that Ripple keeps nextest's order. ADR-NEXTEST records the decision and its reason. No code changed.

**To revisit this, start with the section "Decision and how to revisit it" in the README of `~/Work/local/experiments/2026-12-29-ripple-test-order`** (only on the maintainer's machine). The folder holds the scripts, the faults, the logs, the baseline, and the build of Ripple. The simulation of a new order reads only these files and takes less than a second. Real runs need step 90 of the playground (47511d20).

Look again if one of these holds:

- The time before the first test falls well below 7.5 s.
- CI needs a faster first failure. Model the slots and priorities of that CI first, because the simulation gives each test one equal slot.
- Another workspace finds its failures late. Today's order depends on package names.

If an order gets built, take few functions first: it needs only the baseline, and a passing full suite took 24.0 s against 23.8 s. Set no order if the user's configuration sets any priority.

Ruled out:

- Short tests first. A passing full suite took 33.2 s instead of 23.8 s, and the baseline stores no durations.
- Writing a priority into the user's configuration. A tool configuration for `profile.default` does the same and leaves the file alone.
