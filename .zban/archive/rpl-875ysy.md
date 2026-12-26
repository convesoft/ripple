---
title: Make the terminal interruption test pass under load
status: done
type: bug
priority: low
discovered_from: rpl-nwp9nj
created_at: 2026-12-25T14:55:59Z
closed_at: 2026-12-26T11:38:55Z
---

The test `an_interruption_in_a_terminal_stops_every_tool_once` in `crates/cargo-ripple/tests/full_collection.rs` can fail when the machine is busy. `assert_one_interrupt` then finds no `signals` file, so the shell of the "counted test" mode did not record its SIGINT.

Seen once in `pnpm run checks` at a load average above 30. With 24 copies at once, 2 of 48 runs failed on 180e0b2 and 0 of 48 on the branch of rpl-nwp9nj. It passed 5 of 5 alone on both. The cause is unknown.

See [ADR-INTERRUPTION](../docs/collection.mara.md).

- [x] Find out whether the test or Ripple loses the signal.
- [x] Fix the cause, and run 24 copies at once twice without a failure.

## Summary of Changes

**Cause: the fixture of the test lost the signal, not Ripple.** The "counted test" mode ran a Bash script (`sh` is Bash 5.3 here).

- Measured: in all 5 losses of a diagnostic build, Ripple saw one SIGINT and sent one, and a witness process in the shell's group received it. The shell recorded nothing, and nextest killed it after 10 seconds. `signals` was never written, so the test did not read too early.
- Measured with a debugger on the installed shell: a SIGINT that arrives after Bash has reaped a foreground command, but before `wait_for` goes on, never runs the trap (3 of 3). Without a trap, Bash goes on as well (3 of 3). In the `wait` builtin the trap runs (3 of 3).
- Read in the source of Bash 5.3.20: in that window, the handler only sets `wait_sigint_received`, which nothing reads any more.
- Inferred: the failures in the report have this cause. The symptom is the same, and `mv`, which announced the shell, ends just when the test sends the signal.

**Change:** only `crates/cargo-ripple/tests/full_collection.rs`. The "counted test" mode counts SIGINT in a handler of its own and announces itself after it has installed the handler. The "blocked build" and "stubborn build" modes block in the build script's program instead of a shell, since the same loss could hit "blocked build". The assertions are unchanged.

**Proof**, each with 24 copies at once on a machine that was busy with other work:

| Workload | Before (7d01e1a) | After |
| --- | --- | --- |
| The test, two rounds of 48 runs | 0 of 96 failed | 0 of 96 failed |
| Only the "counted test" mode, 384 interrupts | 5 lost | 0 lost |

The unchanged test did not fail in this session. The loop over its "counted test" mode showed the loss. All 5 losses came from a signal to Ripple alone, none from Ctrl-C.

Faulty controls: the test fails if Ripple repeats the signal of the terminal at once, and if Ripple passes no signal on. `pnpm run checks` passes.

Ruled out: a loss in Ripple or nextest, a read before the file was written, and a foreground command that handles SIGINT and exits with 0, after which Bash does run the trap. A shell that uses `wait` was not chosen, because it still depends on how Bash handles signals.
