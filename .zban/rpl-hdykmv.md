---
title: Count a call-site position only where the marked function can be called
status: todo
type: task
parent: rpl-9ybw0t
blocked_by:
  - rpl-699fr0
discovered_from: rpl-zwftwa
created_at: 2026-12-29T20:35:48Z
---

Since `rpl-zwftwa`, any use of a name that a `#[track_caller]` function of the workspace has gives code a position. Ripple compares names only, so production code gets one if it shares a name with a marked helper of a test target. A line shift above it then selects many tests without need.

A blank line at the top of a file of Mara, on the state before step 90 of the replay branch, with Ripple at 9072996 (`main`) and at dcfe9e9 (this rule):

| File | `main` | This rule | Names that cause it |
| --- | --- | --- | --- |
| `crates/mara-engine/src/document.rs` | 14 | 665 | The closure `refused` in `parse_within`. The method `diagnostics`, which `Document::refusal` calls. |
| `crates/mara/src/cli/query.rs` | 14 | 779 | The functions `gate` and `report`, which a constant names, so whole packages count. |
| `crates/mara/src/rules/explain.rs` | 15 | 74 | The variable `rows` in `Provenance::finish` and `reply`. The parameter `after` of `aborted` and `settled`. |

All these names are marked only on helpers in `crates/mara/tests`. Narrowing by the package or target that can call the marked function could remove this cost. Deciding when a variable hides the function is ruled out, because two attempts left out tests.

- This waits for the maintainer's decision on `rpl-699fr0`, because comparing compiled code may replace this rule.
- Production code can sometimes call a helper of a test target. If a test target implements a trait of the library and marks the method, generic code of the library can call it, and then the position is in the library. A narrower rule must keep this case.

- [ ] After the decision on `rpl-699fr0`, check whether this rule remains.
- [ ] Add the trait case to the corpus of `reference_selection`, with a line shift in the generic library code.
- [ ] Narrow the rule, and measure the three files above again.

See [ADR-ITEM-HASHES, REQ-UNCERTAIN-CHANGES](../docs/selection.mara.md).
