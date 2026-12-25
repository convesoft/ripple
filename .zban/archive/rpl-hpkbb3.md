---
title: Place declared runtime files beside the instrumented programs
status: done
type: bug
priority: high
parent: rpl-9ybw0t
discovered_from: rpl-4j4zz0
created_at: 2026-12-25T17:36:46Z
closed_at: 2026-12-25T21:09:27Z
---

A collection builds into `target/ripple/build-<hash>`. A test that finds a file by its place beside the built program fails in a collection and passes in an ordinary run.

Mara looks for Soufflé at `../souffle-2.5/souffle` from its executable and for `libmara_node.so` beside it. With cargo-affected, `scripts/coverage-artifacts.sh` links both into `target/affected/build` before the collection. With Ripple, nothing can link them, because Ripple creates the directory and runs the tests in one command. A fresh CI job therefore cannot collect.

Reproduction: a package whose program asserts that `current_exe()/../../tool-1.0/tool` exists, a test that starts it, and a file at `target/tool-1.0/tool`. `cargo nextest run` passes. `cargo ripple collect --full` reports `tests-failed`.

The project declares such files under `runtime` already. Ripple keeps its private build directory and links each declared path of the ordinary target directory to the same place in it. There is no option.

- [x] Record the contract in Mara.
- [x] Write the tests through the built command first: the reproduction with `--full` and `--diff`, a library beside the program, a declared directory, a collision with a build output, a stale link, a missing file, `--target`, and the selection after a change of the content.
- [x] Link the declared paths after the build and before any test binary starts. Remove the links of an earlier collection before the build.
- [x] Settle `rpl-gx3xx5` with its reproduction.
- [x] Tell a caller about it in the README.

## Summary of Changes

A collection links each path that `runtime` declares below the ordinary target directory to the same place in its private build directory. It does so after the build and before any test binary starts. There is no option.

- Only single files can be declared. A directory under `runtime` stays an error (`unknown-inputs`).
- A missing file gets no link, and the collection goes on without it.
- A declaration with `..`, or one that reaches the target directory only through a link, gets the place of the directory that it resolves to.
- Mara declares `target/souffle-2.5/souffle` and `target/debug/libmara_node.so`.
- The links go into both private directories, the one with the programs and the one with the test binaries, since a test can start from the place of its own binary.
- If the build put something at the place of a declared path, the collection ends with `setup-failed` before any test runs. Keeping the build output would store a digest of another file than the tests saw.
- The next collection removes recorded links before it builds. If the record names a path outside the two directories with links, it removes nothing and refuses.
- A baseline that would take the place of a private file, such as `collection.lock`, is refused before the build.
- A lock keeps two collections out of one private build directory at a time.

Mara: added REQ-RUNTIME-FILES and ADR-RUNTIME-LINKS.

Proof: `pnpm run checks`. The cases are in `crates/cargo-ripple/tests/runtime_files.rs`. Those for the defects that a review of ae08a0e found failed on that code merged with `main`.

Ruled out:

- `--build-dir` (PR 40). Cargo and Ripple wrote into a directory that the caller also controls. Two reviews found 8 and then 5 serious defects from that one cause.
- Copies of the files. They cost time and space, and go stale during a run.
- Leaving links in place during the build. A build script could write through one into the ordinary file.
- Digests of declared directories. Three of the six defects in the review came from them, and Mara needs only single files.
- No link for a declaration with `..`. The test would take the path without the file, and the baseline would not show it.

Not covered: Mara itself did not run with this change. The executable bit of a declared file is `rpl-x2mppr`.
