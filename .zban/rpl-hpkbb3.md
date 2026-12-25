---
title: Let a caller place files beside the instrumented programs
status: todo
type: bug
priority: high
parent: rpl-9ybw0t
discovered_from: rpl-4j4zz0
created_at: 2026-12-25T17:36:46Z
---

A collection builds into `target/ripple/build-<hash>/target`. The hash covers the absolute path of the workspace, so it differs between checkouts, and no report or option names the directory. A test that finds a file by its place beside the built program fails in a collection and passes in an ordinary run.

Mara looks for Soufflé at `../souffle-2.5/souffle` from its executable and for `libmara_node.so` beside it. With cargo-affected, `scripts/coverage-artifacts.sh` links both into `target/affected/build` before the collection. With Ripple, nothing can link them: Ripple creates the directory and runs the tests in one command. The verification in rpl-4j4zz0 had to watch for the directory and link the files during the build.

A caller can collect once, let it fail, and look for the directory. That does not work in a fresh CI job without a wasted run.

Reproduction: a package whose program asserts that `current_exe()/../../tool-1.0/tool` exists, a test that starts it, and an empty file at `target/tool-1.0/tool`. `cargo nextest run` passes. `cargo ripple collect --full` reports `tests-failed`, and the program names `target/ripple/build-<hash>/target/debug/../tool-1.0/tool` as missing.

See [REQ-INSTRUMENTATION](../docs/collection.mara.md), [ADR-COLLECT-REPORT](../docs/interface.mara.md).

- [ ] Give a caller a documented way to put files beside the instrumented programs before the tests run. A fixed directory in the target directory is one option. An environment variable or a report field with the path is another.
- [ ] Record the choice in Mara, since it becomes a public contract.
