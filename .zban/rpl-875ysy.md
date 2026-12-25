---
title: Make the terminal interruption test pass under load
status: todo
type: bug
priority: low
discovered_from: rpl-nwp9nj
created_at: 2026-12-25T14:55:59Z
---

The test `an_interruption_in_a_terminal_stops_every_tool_once` in `crates/cargo-ripple/tests/full_collection.rs` can fail when the machine is busy. `assert_one_interrupt` then finds no `signals` file, so the shell of the "counted test" mode did not record its SIGINT.

Seen once in `pnpm run checks` at a load average above 30. With 24 copies at once, 2 of 48 runs failed on 180e0b2 and 0 of 48 on the branch of rpl-nwp9nj. It passed 5 of 5 alone on both. The cause is unknown.

See [ADR-INTERRUPTION](../docs/collection.mara.md).

- [ ] Find out whether the test or Ripple loses the signal.
- [ ] Fix the cause, and run 24 copies at once twice without a failure.
