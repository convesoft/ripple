---
title: Leave Cargo's target directory out of the inputs without a cache mark
status: done
type: bug
parent: rpl-9ybw0t
discovered_from: rpl-ebp9en
created_at: 2026-12-25T14:28:13Z
closed_at: 2026-12-25T14:48:52Z
---

A snapshot leaves out `target/` only if an ignore rule covers it or it holds a `CACHEDIR.TAG`. Cargo and Ripple write that mark only when they create the directory. Restore just `target/ripple/baseline.sqlite` into a checkout without an ignore rule, and the directory exists without a mark. The first `select` builds there and answers. The second one reports every build output as an added input and selects more tests. A review of PR 26 reproduced this with 50 added paths. `collect` has the same gap.

See [REQ-WORKSPACE-CHANGES](../docs/selection.mara.md) and [ADR-COLLECTION-INPUTS](../docs/collection.mara.md).

- [x] Leave out the target directory that Cargo reports for the request, whether or not it has a mark. Keep the baseline files rule for a baseline stored elsewhere.
- [x] Restore only the baseline into a tree without ignore rules. Run `select` twice and verify the same answer and no added path.

## Summary of Changes

`Workspace::read` now keeps the target directory that `cargo metadata` reports and the one that `--target-dir` names. `select` and `collect` leave out untracked files below them, with or without a cache mark. This also covers the clean checkout test of `collect`. Tracked files and inputs of the stored baseline still count. Paths decide exactly: only the workspace root is canonicalized, and a directory that holds a package of the workspace is never left out.

Text changed, status kept: REQ-WORKSPACE-CHANGES, ADR-COLLECTION-INPUTS.

Proof: `cargo nextest run -p cargo-ripple -E 'test(build_outputs) + test(only_the_exact)'`. The two `build_outputs` tests failed before the fix, one with `unbounded-change` on the second `select`, the other with `not-stored`. All three pass now, and so does `pnpm run checks`.

Ruled out:

- Writing the missing mark into an existing directory. `select` would then write into a directory that it did not create, and `--target-dir src` would hide sources.
- Following a link at the target directory. It can lead to sources.
- Always leaving out `<workspace>/target`. That is a guess by name if the caller moves the directory.

Limit: if a request moves the target directory, an older unmarked `target/` counts as an input, since Cargo no longer names it.

## Follow-up: sources in the target directory

A review of PR 29 found that the exclusion hid real sources, since it trusted that nothing a build reads lies in the target directory. Two changes answer that:

- It keeps the inputs in the target directory that the previous baseline lists.
- A package counts as inside the directory by its own directory, not only by the real path of its manifest. A linked manifest no longer hides it.

Text changed, status kept: REQ-WORKSPACE-CHANGES, ADR-COLLECTION-INPUTS.

Proof: `cargo nextest run -p cargo-ripple --test selection_report -E 'test(target_directory)'`. Both tests failed at 87b2512 and pass now. Each covers one part:

- Package directory: `a_target_directory_never_hides_a_package_with_a_linked_manifest`.
- Previous inputs: `a_collection_keeps_the_recorded_inputs_in_its_target_directory`.

Proof that generated files stay out: `cargo nextest run -p cargo-ripple --test full_collection a_file_that_a_build_script_writes_into_the_target_directory_is_no_input`. It failed at eda893c, in Git with `dirty-checkout` and without Git with the file among the inputs. It passes now, and so does `pnpm run checks`.

Ruled out:

- Adding the files in the target directory that rustc recorded reading. Commit eda893c did this, and a re-check found that it breaks an ordinary collection. A build script can write `target/generated.rs` for an `include!`. In Git the collection then stopped as `dirty-checkout`. Without Git the generated file became an input. No exact rule tells a source from a generated file there.
- Reading every file of the directory before the build. It would hash all build outputs and still not tell them from sources.

Limits:

- Without Git, a source file inside the target directory is an input only if an earlier baseline lists it. A first collection with the target directory pointed at a directory of sources misses them. Keep sources out of the target directory or track them in Git.
- A link inside the target directory that is retargeted goes unnoticed. This was reproduced at 87b2512 and eda893c with `--target-dir data` and a link `data/math.rs`.
