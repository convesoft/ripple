---
title: Narrow a package-wide change by its compiled code
status: todo
type: feature
parent: rpl-n4trbd
blocked_by:
  - rpl-f17z88
created_at: 2026-12-29T16:22:14Z
---

Build the comparison that rpl-f17z88 tried into the selection, if the maintainer approved it. Otherwise cancel this.

Where the source comparison gives a path the effect `packages`, select the tests that ran a compiled function that differs. Keep `packages` for everything that the comparison cannot explain, and say in the report which of the two applied.

- [ ] Accept the decision that rpl-f17z88 proposed, and update ADR-CHANGE-EFFECTS and REQ-UNCERTAIN-CHANGES.
- [ ] Store what the comparison needs in the baseline.
- [ ] Add the edits of the prototype to the corpus of `reference_selection`. No failing test may be left out.
- [ ] Repeat the steps of the prototype with the built program and record both counts and the time of `select`.

This changes `selection.rs` and the format of the baseline. Fixes for the known misses in `corpus.toml` change them too, so agree on the order first.

See [ADR-CHANGE-EFFECTS, REQ-UNCERTAIN-CHANGES](../docs/selection.mara.md) and [ADR-BASELINE](../docs/baseline.mara.md).
