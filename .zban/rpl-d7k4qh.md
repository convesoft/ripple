---
title: Investigate running the most relevant tests first
status: todo
type: task
priority: low
parent: rpl-n4trbd
created_at: 2026-12-29T16:22:14Z
---

A small selection still takes as long as its slowest test. In Mara, cargo-affected picked 11 to 13 % of the tests and saved little time, because tests of the daemon wait 10 s and more. If the tests most likely to fail ran first, a developer would see a failure sooner. Every selected test still runs.

- [ ] Measure on seeded faults in the playground how long the first failure takes now, and with an order that prefers short tests and those that few other changes would select.
- [ ] Find out how nextest can take an order. Its `priority` setting belongs to the configuration of the user, which Ripple copies and otherwise leaves alone.
- [ ] Decide whether the gain is worth it, and ask the maintainer before changing the order that a user sees.

See [GOAL-FOCUSED-TESTS](../docs/product.mara.md), [REQ-RUN-PLAN](../docs/selection.mara.md) and [ADR-NEXTEST](../docs/collection.mara.md).
