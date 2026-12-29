---
title: Investigate coverage from forcibly terminated children
status: todo
type: task
parent: rpl-n4trbd
blocked_by:
  - rpl-v91569
  - rpl-f17z88
discovered_from: rpl-2p5mw3
created_at: 2026-12-24T21:49:14Z
---

Proposal 5 would use continuous LLVM profiles to keep coverage when a child dies before flushing. Mara still needs explicit rules until the evidence justifies a change.

See [ADR-CANDIDATES](../docs/product.mara.md), [RISK-LOST-CHILD](../docs/collection.mara.md).

- [ ] Compare normal and continuous profiles for a controlled interruption on Linux x86-64 and ARM64.
- [ ] Check attribution and completeness against a normal exit. Report the cost and which cases still need rules.

## Added on 2026-12-25

The maintainer said on 2026-12-25, in a Mara thread, that Mara's signal tests are to be fixed in Ripple. The maintainer then agreed in rpl-v91569 to move this issue to `todo` with normal priority and to drop its `deferred` tag. It stays outside the first release. Proposal 5 in ADR-CANDIDATES and RISK-LOST-CHILD stay as written until this issue reports.

Mara has two kinds of test that depend on this. Eight tests end `mara` by a signal and are selected by a name rule. The host test `library_daemon` ends daemons with `SIGKILL`, so its processes write no profile.

rpl-63hwft is a draft that would check whether a Vitest worker that loads a `cdylib` in Node exits normally and writes a profile. If it runs and the worker is killed first, add that worker as a case to compare here.

## Added on 2026-12-29

The maintainer put this issue into the epic rpl-n4trbd as an investigation. It can run beside rpl-d7k4qh and rpl-q9az3t.

Rules select Mara's slow daemon and signal tests for every edit to the sources of the engine or the CLI. First find out what that costs.

- [ ] Take the comparison table of rpl-f17z88 and its times for each test. For steps whose change does not affect these tests, find out how much longer the selection takes with them than without them. Tests run in parallel, so a sum of their durations overstates that. Run a few steps both ways if the table does not settle it.
- [ ] Measure `library_daemon` the same way in a disposable copy of Mara, because the commands of the playground leave out `mara::hosts`. Report it apart from the others.
- [ ] If the cost is little, tell the maintainer and stop here. The two tasks at the top are then not needed.
- [ ] Otherwise do the two tasks at the top and bring the maintainer a recommendation before Ripple changes.

rpl-63hwft and rpl-8a2nde, on the Node addon, wait until after the first release. A Vitest worker is therefore no case to compare here.
