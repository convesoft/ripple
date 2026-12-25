---
title: Handle unusual JUnit destinations and tool configurations safely
status: done
type: bug
parent: rpl-9ybw0t
discovered_from: rpl-nwp9nj
created_at: 2026-12-25T15:05:29Z
closed_at: 2026-12-25T16:07:11Z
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

- [x] Refuse a report whose directories would take the place of the baseline or a file that belongs to it.
- [x] Refuse a report destination that is not a regular file, without opening it.
- [x] Keep Ripple's tool configuration apart from one that the caller names `ripple`, or refuse that name with a clear reason.
- [x] Test each case through `run` and `collect --full`, and remove the limits from ADR-RUN-REPORT.

## Summary of Changes

- A report whose directories would take the place of the baseline or a file that belongs to it is refused. Ripple walks the path as nextest creates it, so a directory before a `..` counts. This also covers the store of nextest, `<store.dir>/<profile>`, which nextest creates for every profile with a report, even to list tests. The original report did not name that case. `run` and `select` check it before a listing.
- A destination that exists and is not a regular file is refused without being opened. Ripple reads the report with `open_file`, so a pipe that appears during the run cannot block it either.
- Ripple gives its tool configuration the first free name among `ripple`, `ripple-1`, and so on.
- Items: ADR-RUN-REPORT, ADR-COLLECT-REPORT, ADR-RUN-EVIDENCE, REQ-READ-ONLY.

Proof: `pnpm run checks` passed, 271 of 271 tests. The new cases failed on 2eaa3ad. Without the check before a listing, the store check, the check for a regular file, or `open_file`, a regression test fails or hangs. With the real nextest and a pipe that a test creates at the destination, SIGTERM ended `run` after 14 seconds.

Ruled out:

- `open_file` alone does not solve the pipe. Ripple would go on, and nextest would then wait for a reader.
- Refusing the tool name `ripple` is not needed, because nextest accepts any other free name.
- Overriding `store.dir` in Ripple's tool configuration does not work, because the user's file has priority.

## Follow-up: two cases from the review of PR 35

- `junit.path = "missing/../pipe"` with `missing` absent still hung `run` and `collect`, because the check for a regular file looked through the missing directory. It now looks at the path that nextest reaches after it has created the directories, with the same resolution as the comparison with the baseline.
- A build script could set `store.dir` to a side file of the baseline during the first listing, and the second listing then created the directory. Every listing now goes through one function that checks the store right before nextest starts. This includes the listings for path rules. `collect` reports `conflicting-report`, and `run` and `select` report an `error`.

Proof: `pnpm run checks` passed, 273 of 273 tests. With the sources of 2a999da, the pipe hung `run` and `collect --full`, and a directory in its place gave `run-failed` in `collect --full`. The changed `store.dir` left a directory beside the baseline in `select`, `run`, and `collect --full`. These tests fail there and pass with the fix:

- `a_run_looks_for_a_pipe_where_nextest_will_write_the_report`
- `a_collection_never_waits_for_a_pipe_in_the_place_of_the_report`
- `a_build_cannot_lead_the_store_of_nextest_to_the_baseline`
- `a_build_cannot_lead_the_report_of_nextest_to_the_baseline`

Remaining limit: a configuration, link, or file that changes between the check and the moment nextest reads or writes it.
