---
title: Prepare the npm packages for their first release
status: todo
type: task
tags:
  - maintainer
related:
  - rpl-18rrta
  - rpl-4j4zz0
discovered_from: rpl-pz6m52
created_at: 2026-12-25T15:54:58Z
---

The [packaging script](../packages/ripple/scripts/pack.mjs) builds the three npm packages, but nothing builds the release executables or publishes them. Only the maintainer publishes.

See [ADR-NODE-DISTRIBUTION](../docs/decisions.mara.md) and [ADR-NODE-API, REQ-PLATFORMS](../docs/interface.mara.md).

- [ ] Build `cargo-ripple` in the release profile on Linux x86-64 and ARM64. Choose the oldest supported glibc and check the executables against it.
- [ ] Run the Node tests with the ARM64 executable on an ARM64 machine.
- [ ] Add the licenses of the linked Rust crates, the standard library, and SQLite to the platform packages.
- [ ] Remove `private` from the packed manifests, and set up trusted publishing for the three packages.
