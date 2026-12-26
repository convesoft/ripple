---
title: Select the tests that compile a file when a path rule also matches it
status: todo
type: bug
priority: critical
parent: rpl-9ybw0t
related:
  - rpl-ybj4e8
discovered_from: rpl-4j4zz0
created_at: 2026-12-26T09:17:12Z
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

- [ ] Decide which rules may explain a compiled file.
- [ ] Decide the same for a file without Rust code that no crate compiles, such as a fixture that a test reads when it runs.
- [ ] Test the reproduction through the built binary.
