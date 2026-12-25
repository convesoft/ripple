---
title: Handle unusual JUnit destinations and tool configurations safely
status: todo
type: bug
parent: rpl-9ybw0t
discovered_from: rpl-nwp9nj
created_at: 2026-12-25T15:05:29Z
---

`Destination::choose` in `crates/cargo-ripple/src/collection/report.rs` accepts three setups that it cannot handle. `run` and `collect --full` share it.

See [ADR-RUN-REPORT, ADR-COLLECT-REPORT](../docs/interface.mara.md), [ADR-RUN-EVIDENCE](../docs/collection.mara.md), [REQ-READ-ONLY](../docs/baseline.mara.md).

## A report below a side file of the baseline

1. Collect with `--baseline target/valid.sqlite`.
2. Set `junit.path = "../../valid.sqlite-wal/junit.xml"` in the profile `w`.
3. Run `cargo ripple run --baseline target/valid.sqlite -- --profile w`. It succeeds, and nextest creates the directory `target/valid.sqlite-wal`.
4. Run `cargo ripple select --baseline target/valid.sqlite`. It exits with status 1, because another program seems to have left changes to the baseline. The bytes of the database are unchanged.

With `collect --full` in step 3, the collection refuses to store its result (`unreadable-baseline`, status 2) and leaves the same directory. `overwrites` compares the report with each file of the baseline, but not the directories above the report.

## A named pipe

1. Set `junit.path = "junit.xml"` in the profile `f`, and run `mkfifo target/nextest/f/junit.xml` after creating its directory.
2. Run `cargo ripple run -- --profile f`. It blocks before nextest runs, while it opens the pipe to read the previous report.
3. Send SIGTERM. The process does not end.

`collect --full` blocks in the same way after its build.

## The tool name `ripple`

Pass `--tool-config-file ripple:<path>` with a profile that writes no JUnit report. Ripple adds its own configuration under the same tool name. Nextest exits with status 96 and ``tool `ripple` already provided config file``. `run` and `collect --full` both report that nextest gave no test results.

## Scope

`collect --full` on `origin/main` (180e0b2) has all three gaps. The reproductions used a build of the branch of PR 30. For `origin/main` itself this is inferred from the code: PR 30 changes neither `Destination::choose` nor its use in `collect_for`.

## Tasks

- [ ] Refuse a report whose directories would take the place of the baseline or a file that belongs to it.
- [ ] Refuse a report destination that is not a regular file, without opening it.
- [ ] Keep Ripple's tool configuration apart from one that the caller names `ripple`, or refuse that name with a clear reason.
- [ ] Test each case through `run` and `collect --full`, and remove the limits from ADR-RUN-REPORT.
