---
title: Provide a typed Node API backed by the packaged Ripple binary
status: todo
type: feature
parent: rpl-9ybw0t
blocked_by:
  - rpl-9zth04
  - rpl-nwp9nj
created_at: 2026-12-24T21:49:14Z
---

nx-rust needs synchronous inspection when hashing a task and typed results for longer operations. It must work without a separate installation of `cargo-ripple`.

See [ADR-NODE-DISTRIBUTION](../docs/decisions.mara.md), [REQ-NODE-API, REQ-JSON, REQ-CAPABILITIES, REQ-EXIT-STATUS, REQ-PLATFORMS](../docs/interface.mara.md).

- [ ] Build the platform packages under `packages/`. Install a locally packed artifact into a disposable Node project without publishing.
- [ ] Resolve the matching executable. Expose synchronous inspection and typed operations for every command. Validate the report version and distinguish process failures from Ripple outcomes.
- [ ] Compare CLI and Node results for the same workspace, including a failed test, a refusal, an empty selection, and a full-suite fallback.
