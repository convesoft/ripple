---
title: Stop a tool that starts just as the terminal interrupts Ripple
status: todo
type: bug
parent: rpl-9ybw0t
discovered_from: rpl-875ysy
created_at: 2026-12-26T11:55:30Z
---

Ctrl-C between the interruption check and `spawn()` in `crates/cargo-ripple/src/process.rs` (lines 196 to 227 at 49f80bd) can miss the new foreground tool. Ripple assumes the terminal already signalled the tool and does not forward the signal.

Found by the review of PR 54 and reproduced with the unchanged executable under GDB: Ctrl-C sent through a pseudo-terminal immediately before nextest was spawned. The test then ran and wrote its marker. Ripple still reported the interruption and kept the baseline, so no data was lost. The harm is a tool that keeps running after the user interrupted.

This is not the cause of rpl-875ysy, whose failures came after the tool had announced itself.

See [ADR-INTERRUPTION](../docs/collection.mara.md).

- [ ] Reproduce without a debugger by controlling the ordering at the spawn boundary in a test.
- [ ] Close the window: a tool spawned after an interrupt was received is stopped, exactly once.
- [ ] Check the related ordering the review left open: a second signal sent to Ripple alone during shutdown.
