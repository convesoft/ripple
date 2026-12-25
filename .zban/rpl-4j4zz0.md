---
title: Verify the replacement in Mara and nx-rust on both Linux architectures
status: todo
type: task
parent: rpl-9ybw0t
blocked_by:
  - rpl-pz6m52
created_at: 2026-12-24T21:49:14Z
---

Prove that a local developer and CI can use the packaged tools on Linux x86-64 and ARM64. Use disposable copies of both consumers. The [Mara measurements](../docs/background.mara.md) identify representative edits and gaps. Test counts can change as the suite grows.

See [ADR-FIRST-RELEASE](../docs/index.mara.md), [REQ-PLATFORMS, REQ-NODE-API, REQ-SELECTION-REPORT](../docs/interface.mara.md), [ADR-REFRESH-POINT, REQ-BASELINE-IDENTITY, REQ-REFRESH-OUTCOME](../docs/baseline.mara.md).

- [ ] Collect in a main checkout and copy the snapshot to a worktree. Repeat the nightly collection and pull request flow on each architecture. Exercise the actual nextest profiles.
- [ ] Compare the selected tests with full runs for narrow CLI edits, shared code, host inputs, killed children, and the restrictive umask case. Record omissions, extra selections, and collection cost.
- [ ] Exercise nx-rust task hashing and a baseline replacement at the same commit. Preserve dependent suites, opt-outs, per-crate JUnit reports, and separate doctests.
- [ ] Demonstrate the workflow without reading SQLite, matching diagnostics, or supplying a compiler wrapper. Report any remaining consumer changes before rollout.

- [ ] Reproduce both [Mara failures](../docs/background.mara.md) on the packaged tools. After a manifest change and refresh, a narrow edit must avoid rerunning the whole crate because of the earlier change.
- [ ] Apply [ADR-EXACT-EXECUTION and REQ-EXECUTED-SET](../docs/collection.mara.md) to a differential collection under `ci-affected`. Compare the plan with the independent nextest report by identity. Require the performance binary to stay excluded and reject a mismatched report without publishing.
