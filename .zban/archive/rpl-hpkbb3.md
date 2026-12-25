---
title: Let a caller place files beside the instrumented programs
status: done
type: bug
priority: high
parent: rpl-9ybw0t
discovered_from: rpl-4j4zz0
created_at: 2026-12-25T17:36:46Z
closed_at: 2026-12-25T19:07:23Z
---

A collection builds into `target/ripple/build-<hash>/target`. The hash covers the absolute path of the workspace, so it differs between checkouts, and no report or option names the directory. A test that finds a file by its place beside the built program fails in a collection and passes in an ordinary run.

Mara looks for Soufflé at `../souffle-2.5/souffle` from its executable and for `libmara_node.so` beside it. With cargo-affected, `scripts/coverage-artifacts.sh` links both into `target/affected/build` before the collection. With Ripple, nothing can link them: Ripple creates the directory and runs the tests in one command. The verification in rpl-4j4zz0 had to watch for the directory and link the files during the build.

A caller can collect once, let it fail, and look for the directory. That does not work in a fresh CI job without a wasted run.

Reproduction: a package whose program asserts that `current_exe()/../../tool-1.0/tool` exists, a test that starts it, and an empty file at `target/tool-1.0/tool`. `cargo nextest run` passes. `cargo ripple collect --full` reports `tests-failed`, and the program names `target/ripple/build-<hash>/target/debug/../tool-1.0/tool` as missing.

See [REQ-INSTRUMENTATION](../docs/collection.mara.md), [ADR-COLLECT-REPORT](../docs/interface.mara.md).

- [x] Give a caller a documented way to put files beside the instrumented programs before the tests run. A fixed directory in the target directory is one option. An environment variable or a report field with the path is another.
- [x] Record the choice in Mara, since it becomes a public contract.

## Summary of Changes

`collect --full` and `collect --diff` accept `--build-dir <path>`, and the Node function `collect` accepts `buildDir`. The path is the target directory that Ripple gives to Cargo. A program lies at `<path>/debug/<program>`, so a tool at `<path>/tool-1.0/tool` is found. Private and intermediate files lie in `<path>/ripple`. The default is as before. The contract is in REQ-BUILD-DIRECTORY and ADR-BUILD-DIRECTORY, both Draft.

The new cause `unusable-build-dir` (outcome `refused`) covers a path that is no directory, the ordinary target or build directory or a parent of one, a directory that holds the workspace or a package, a directory that holds or displaces a file of the baseline, and a directory that another collection uses.

The directory is no context input. `select` and `run` always use the ordinary target directory, and the place changes neither what is compiled nor what a test runs. The content of a file that the caller adds belongs under `runtime`.

Proof: `pnpm run checks` passes. `tests/build_directory.rs` runs the reproduction, the refusals, two checkouts and an ordinary build in one directory, reuse across directories, and directories inside and outside the workspace. In a scratch copy without the separate intermediate files, the lock, the refusals, and the rule for inputs, the four tests of these protections fail.

Ruled out:

- One directory for final and intermediate files. Cargo compares only the times of files, so it reuses the crates of another checkout and of an ordinary build. Ripple would have to refuse the directory after each change of the wrapper plan.
- A fixed directory, or the path in a report. The maintainer decided that the caller chooses.
- An environment variable or a configuration key. One way to say it is enough.
- The directory as a context input. No baseline would ever fit a selection.

A check with plain Cargo confirmed the first point: with a shared target directory, the second of two checkouts ran the program of the first.

## Redesign after the review

The first version treated the directory as a shared place and listed dangerous values. A review found eight defects, most of them values or states that the list missed. The directory is now dedicated to one checkout, and Ripple proves that before Cargo runs. This replaces what the summary above says about sharing, the lock, and undeclared context.

- The mark `.ripple-build-dir` names the owner and serves as the lock. Ripple accepts a directory only if it is missing, has the mark of this checkout, or has no mark and no build output. The usual directory gets a mark too.
- The directory lies outside the checkout or below the ordinary target directory.
- The path is resolved as the system does it. A link that leads to nothing and a `..` after a missing directory are refused.
- Links in place of output directories are refused. After the build and before the tests, Ripple checks the baseline and the place of the outputs.
- A declared file that differs between the two directories makes the baseline unusable for later requests.
- A failed collection reads the baseline again and never calls a changed one intact.

ADR-BUILD-DIRECTORY holds the complete rule and the limits.

Proof: `tests/build_directory.rs` holds a test for each finding. They failed at 15245bc and pass now. The reproduction above also passes in the layout of Mara, with links to one Soufflé and one addon.

Dropped: two checkouts, or a collection and an ordinary build, can no longer use one directory in turn.

Also ruled out: recording only the declared file of the chosen directory. A test can read the ordinary file by its path, and its coverage would then be reused for another content.
