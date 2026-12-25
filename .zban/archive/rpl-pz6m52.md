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
- `packages/ripple/scripts/pack.mjs` holds one table of the platform packages, writes their manifests with the Cargo version, and rejects an executable for another architecture.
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

## Review Fixes

Two reviews of PR 33 found these problems. Each test below fails without its fix, unless noted.

- **Cancellation:** `addAbortListener` delivers the abort even if another listener stops the event. Test: "lets Ripple finish its report after an abort".
- **Wrong release:** each call compares the version of the platform package with the declared one. Another version gives the process error `mismatched-executable`. Test: "runs only the executable of its own release".
- **Packaging:** `pack.mjs` refuses anything but a regular file, sets mode 0755, and checks the path, size, and mode that npm found in the tarball. Test: "packs only a regular file and makes it executable".
- **Stale binary:** the tests take the path from the messages of `cargo build`. Checked by hand with `CARGO_TARGET_DIR` set and an old file in `target/debug`: the parity tests failed before and pass now.
- **UTF-8:** an invalid byte in standard output gives `no-report`. Test: "rejects a report with a byte that is not UTF-8".
- **Samples:** each report matches every outcome, so a new `FailureCode` does not compile until the samples decide about it. Checked by hand with an extra code. Only `RIPPLE_WRITE_SAMPLES=1` writes the fixture. Test: `only_an_explicit_request_replaces_the_samples`.
- **Types:** `formats.reports` can lack a name. `changes` requires `identity`. An `error` of `run` has no failed test, and a collection has at most one reason for the full suite. Tests: "has types that a caller can narrow without the types of Node" and "rejects fields that Ripple never reports together".
- **Dependencies:** one table in `pack.mjs` gives both platform manifests and the optional dependencies. Test: "declares both platform packages in exactly its own version".

The rules for failed tests and for the two fallback lists follow from the control flow in `run.rs` and `collect.rs`. The Rust types do not enforce them.

Proof: `NX_DAEMON=false NX_USE_LOCAL=true pnpm run checks` passed with 267 nextest cases and 20 Node tests. `pnpm exec mara schema validate` and `pnpm exec mara project validate`: valid.
