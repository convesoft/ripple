---
title: Provide a typed Node API backed by the packaged Ripple binary
status: done
type: feature
parent: rpl-9ybw0t
blocked_by:
  - rpl-9zth04
  - rpl-nwp9nj
created_at: 2026-12-24T21:49:14Z
closed_at: 2026-12-25T16:04:40Z
---

nx-rust needs synchronous inspection when hashing a task and typed results for longer operations. It must work without a separate installation of `cargo-ripple`.

See [ADR-NODE-DISTRIBUTION](../docs/decisions.mara.md), [REQ-NODE-API, REQ-JSON, REQ-CAPABILITIES, REQ-EXIT-STATUS, REQ-PLATFORMS](../docs/interface.mara.md).

- [x] Build the platform packages under `packages/`. Install a locally packed artifact into a disposable Node project without publishing.
- [x] Resolve the matching executable. Expose synchronous inspection and typed operations for every command. Validate the report version and distinguish process failures from Ripple outcomes.
- [x] Compare CLI and Node results for the same workspace, including a failed test, a refusal, an empty selection, and a full-suite fallback.

## Summary of Changes

`packages/ripple` holds `@convesoft/ripple`: `capabilitiesSync`, `statusSync`, `selectSync`, `run`, and `collect`. Each returns `{ kind: "report", report }` or `{ kind: "process-error", error }`. ADR-NODE-API (Draft) describes the contract. It implements REQ-NODE-API and parts of REQ-JSON, REQ-FORMAT-VERSIONS, and REQ-PLATFORMS under ADR-NODE-DISTRIBUTION.

- The TypeScript types derive from the shapes that check each report. A Rust unit test builds a sample of every variant and code from the report types and compares them with `crates/cargo-ripple/tests/reports.json`. A new variant or field does not compile there until the sample has it. The Node tests feed each sample through the installed package.
- `packages/ripple-linux-x64-gnu` and `packages/ripple-linux-arm64-gnu` hold the manifests of the platform packages. `packages/ripple/scripts/pack.mjs` packs each one with the Cargo version and rejects an executable for another architecture.
- `pnpm run test` runs the Node tests too, and `pnpm run check` runs the TypeScript compiler, so `t3.json` needs no new entry. Mara also indexes the TypeScript sources and tests of `packages/ripple`, and CI fetches that grammar.

Proof:

- `NX_DAEMON=false NX_USE_LOCAL=true pnpm run checks`: passed. 266 nextest cases and 15 Node tests passed. The Node tests install the packed tarballs without a registry in a temporary project. They compare the CLI with Node for a failed test, a refusal, an empty selection, and a full-suite fallback.
- `pnpm exec mara schema validate` and `pnpm exec mara project validate`: valid.
- ARM64, once by hand: a cross-compiled release build, packed and installed in an emulated ARM64 container, answered `capabilitiesSync` and `statusSync`. No test, selection, or collection ran on ARM64. rpl-j87jm5 and rpl-4j4zz0 cover that.

Ruled out:

- Types generated with `schemars` or `ts-rs`: `Cause`, `Relation`, and `Report` serialize by hand and most codes are plain strings, so the generated types would need manual overrides and still no check at run time.
- Real reports alone as the guard: a run cannot reach every code.
- The platform packages as pnpm workspace members: each install warns about the package for the other architecture.
- An asynchronous `select`: `select` does not watch for signals, so a cancelled call would leave Cargo running.
- musl executables: SQLite needs a musl C compiler, which neither this machine nor CI has by default.
