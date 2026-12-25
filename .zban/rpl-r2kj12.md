---
title: Report the running Ripple build and its capabilities
status: todo
type: feature
parent: rpl-9ybw0t
created_at: 2026-12-24T21:48:06Z
---

nx-rust needs to know which collector it invoked, even when a version manager launches two different builds with the same release number. Make `cargo ripple capabilities --json` work without a baseline.

See [ADR-WORKSPACE](../docs/decisions.mara.md), [ADR-SEPARATE-SELECTION, REQ-CAPABILITIES, REQ-FORMAT-VERSIONS, REQ-JSON, REQ-EXIT-STATUS](../docs/interface.mara.md).

- [ ] Keep the library and command in the same Cargo package. Give the command and its subcommands help with examples.
- [ ] Report the build identifier, supported operations and features, and the independent format versions. Advertise only what the build supports.
- [ ] Check the output and exit status from a real invocation and an invalid request. Verify that a caller can parse exactly one JSON result without reading diagnostic text.

## Shared contracts

Follow [ADR-RESULT-OUTCOME](../docs/interface.mara.md). This issue owns the report types and the mapping from outcome code to exit status. An invalid request exits with 1. List `baseline::FORMAT_VERSION` among the formats.
