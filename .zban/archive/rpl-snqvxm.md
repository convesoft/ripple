---
title: Select the tests that compile a file when a path rule also matches it
status: done
type: bug
priority: critical
parent: rpl-9ybw0t
related:
  - rpl-ybj4e8
discovered_from: rpl-4j4zz0
created_at: 2026-12-26T09:17:12Z
closed_at: 2026-12-26T10:47:54Z
---

A path rule adds tests for the paths it matches. It also "explains" a path that is not Rust and has no hits, so Ripple no longer widens an edit there to the packages that compile the file. A rule written to add a few tests therefore removes all others, and `select` leaves out tests that fail. It says nothing about them.

[REQ-INPUT-RULES](../docs/selection.mara.md) says that a matching change adds tests. [ADR-CHANGE-EFFECTS](../docs/selection.mara.md) says that a rule can explain a compiled file without hits. The code follows the ADR. c4a3343 and 43370f4 behave the same, so #45 and #46 did not cause this.

## Minimal reproduction

One package with Git, `rust-toolchain.toml` of Ripple, and `target` ignored:

```toml
[workspace]
[workspace.metadata.ripple]
version = 1
[[workspace.metadata.ripple.rule]]
paths = ["src/**"]
filterset = "test(=hosts)"
```

```rust
// src/lib.rs, with "1" in src/value.txt
#[test]
fn reads() { assert_eq!(include_str!("value.txt"), "1"); }
#[test]
fn hosts() {}
```

Run `cargo ripple collect --full`, write `2` to `src/value.txt`, then run `cargo ripple select --json`.

| Configuration | Selected | Fails in `cargo nextest run` |
| --- | --- | --- |
| With the rule | `hosts` | `reads` |
| Without the rule | `hosts`, `reads` | `reads` |

## In Mara

Mara at 10968159, profile `ci-affected`, with the rules in the evidence of `rpl-4j4zz0`. The rules for the host tests and the interrupted programs match `crates/mara/src/**`. The rule with `none()` for `*.md` matches every directory, because `*` matches `/`.

| Edit | Failed in the full run | Selected | Omitted |
| --- | --- | --- | --- |
| `[languages.rust]` renamed in `crates/mara/src/cli/code/catalog.toml` | 10 | 24 | 10 |
| The first heading of `crates/mara/src/cli/guide.md` | 2 | 24 | 2 |
| `crates/mara/src/cli/results/reporters.toml` emptied | 17 | 24 | 17 |
| `crates/docs-checks/tests/fixtures/items.md` emptied | 2 | 6 | 2 |

Three of the last 80 commits edit `catalog.toml`. Two more rules in Mara select every failing test. `rpl-4j4zz0` gives them.

## Recommendation

Let only a rule with the filterset `none()` explain a file that the baseline's table `compiled` lists. Any other rule then adds its tests to the packages that compile the file. A rule for a template or README that no test depends on keeps working. This covers the first three edits, but not `items.md`, which a `none()` rule matches. For that case, the README should warn that `*` matches `/`, or `select` should name a compiled file that a `none()` rule explains.

This changes an accepted decision and the selection that users see, so it needs approval.

- [x] Decide which rules may explain a compiled file.
- [x] Decide the same for a file without Rust code that no crate compiles, such as a fixture that a test reads when it runs.
- [x] Test the reproduction through the built binary.

## Summary of Changes

A path rule now adds its tests to those of the packages that compile a file in. Only rules with the filterset `none()` silence such a file, and every matching rule must have it. The reports of `select`, `run`, and `collect` name each silenced file in the new list `silenced`, with entries `{path, rules}`. Human output has one line for each. The reports stay at version 1.

- First box: the maintainer decided that only `none()` may silence a compiled file. Ripple compares the text without spaces and evaluates no filterset.
- Second box: unchanged. For a file that no crate compiles, a matching rule still decides alone, whether the file lies in a package or not. REQ-INPUT-RULES records this boundary.
- A compiled file outside every package, with a rule that names tests, selects the packages that compile it and the tests of the rule. Without a rule it still needs the full suite.

Mara items: REQ-INPUT-RULES, ADR-CHANGE-EFFECTS, ADR-BASELINE-VALUE, ADR-SELECT-REPORT, ADR-COLLECT-REPORT, ADR-RUN-REPORT.

Proof: `pnpm run checks` passed with 371 nextest cases and 29 Node tests. `a_rule_adds_its_tests_to_those_that_compile_the_file` holds the reproduction. Before the fix it selected only `hosts`. `only_rules_that_select_nothing_silence_a_compiled_file` holds rules shaped like those of Mara. Both run the built binary.

Ruled out:

- Evaluating a filterset to see whether it selects nothing. It needs a build, and a mistyped name would silence a file.
- One `rule` for each silenced file. Several `none()` rules can match, and all of them must change before the file counts again.
- Keeping the full suite for a compiled file outside every package once a rule names tests. The rule accounts for the programs that read the file when they run, and the build shows which packages compile it.

The lead repeats the measurement in Mara afterwards. Nothing here ran in Mara. There, an included `.md` file that only the broad `*.md` rule matches, such as `items.md`, stays silenced until that rule names narrower paths.

## Changes after the review

An independent review of PR #49 found two faults with one cause. The code applied rules in three places while it still gathered what the build shows. It now gathers that first. A rule that names tests takes nothing from it, and only rules with `none()` do. This replaces the points above that say otherwise.

- A rule that names tests no longer drops the tests that depend on an input of a build script. The change selects what it selects without the rule, which can be the full suite.
- The same holds for a compiled file outside every package. With a rule that names tests, it now needs the full suite again. The third point under "Ruled out" no longer applies.
- `none()` also silences a data file in a package with a procedural macro, and an input of a build script. `silenced` lists a path exactly if the rules removed a package or the full suite from its effect. The source of a build script is code, so no rule silences it.

Each reproduction is a test in `tests/included_sources.rs` and failed before this change. The failing tests come from a full run of nextest without Ripple.

| Edit | Fails in the full run | Selected before | Selected now |
| --- | --- | --- | --- |
| `shared.txt`, which `reader` includes and the script of `builder` reads | `generated`, `reads` | `hosts`, `reads` | Full suite |
| The same with only `builder` and `host` | `generated` | `hosts` | Full suite |
| A new file that the script declares and that enables a `cfg` | `generated` | `hosts` | Full suite |
| A file in a procedural macro package, with `none()` | `reads` | `reads`, and listed as silenced | None, and listed as silenced |

In the second case, `run` now reports `tests-failed`, and `collect --diff` fails and keeps the baseline. In the last case, the user declares that the file affects no test, so the failing test is left out on purpose.

Proof: `pnpm run checks` passed with 375 nextest cases and 29 Node tests. Mara schema and project validation passed.

## Changes after the second review

The second review found that a wrong filterset went unnoticed when the change needed the full suite. `select` returned that answer before nextest saw the rule, so `run` succeeded and `collect --diff` replaced the baseline. On `main`, the same happened if another change needed the full suite.

Nextest now checks the filterset of every rule that matches a changed path, whatever the selection is. A wrong one is an error and the baseline stays. A valid rule selects what it did before.

- `select` now builds the tests for a full-suite answer if a rule matches a changed path, since nextest needs the build. If that build fails, `select` reports an `error`. Without a matching rule, the answer still costs no build. ADR-CHANGE-EFFECTS and ADR-SELECT-REPORT say so.
- `collect --diff` also lists `fallback_paths` if this check fails.

`a_wrong_rule_for_a_file_that_needs_the_full_suite_is_an_error` and `a_wrong_rule_beside_a_change_that_needs_the_full_suite_is_an_error` run `select`, `run`, and `collect --diff`. Both failed before the change. Proof: `pnpm run checks` passed with 377 nextest cases.

## Verdict in Mara

Measured on 2026-12-26 with d9bb3fd on a copy of Mara at 10968159, profile `ci-affected`, with the same rules and edits as under "In Mara". The fix holds.

| Edit | Failed in the full run | Selected | Omitted |
| --- | --- | --- | --- |
| `catalog.toml` | 10 | 782 | 0 |
| `guide.md` | 2 | 782 | 0 |
| `reporters.toml` | 17 | 782 | 0 |
| `items.md` | 2 | 6 | 2, and `silenced` names the file and the `none()` rule |

Mara must narrow `*.md` in its `none()` rule because of `items.md`. With a narrower rule, that edit selects 17 tests and omits none. The five ordinary edits still select 83, 266, 52, 16, and 31 tests and omit none. The last section of `rpl-4j4zz0` holds the rule and the method.
