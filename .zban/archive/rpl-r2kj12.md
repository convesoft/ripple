---
title: Report the running Ripple build and its capabilities
status: done
type: feature
parent: rpl-9ybw0t
created_at: 2026-12-24T21:48:06Z
closed_at: 2026-12-25T10:24:35Z
---

nx-rust needs to know which collector it invoked, even when a version manager launches two different builds with the same release number. Make `cargo ripple capabilities --json` work without a baseline.

See [ADR-WORKSPACE](../docs/decisions.mara.md), [ADR-SEPARATE-SELECTION, REQ-CAPABILITIES, REQ-FORMAT-VERSIONS, REQ-JSON, REQ-EXIT-STATUS](../docs/interface.mara.md).

- [x] Keep the library and command in the same Cargo package. Give the command and its subcommands help with examples.
- [x] Report the build identifier, supported operations and features, and the independent format versions. Advertise only what the build supports.
- [x] Check the output and exit status from a real invocation and an invalid request. Verify that a caller can parse exactly one JSON result without reading diagnostic text.

## Shared contracts

Follow [ADR-RESULT-OUTCOME](../docs/interface.mara.md). This issue owns the report types and the mapping from outcome code to exit status. An invalid request exits with 1. List `baseline::FORMAT_VERSION` among the formats.

## Summary of Changes

`cargo ripple capabilities` reports the release, build identifier, operations, features, and format versions. It needs no workspace or baseline. The identifier is the SHA-256 of the running executable ([ADR-BUILD-IDENTIFIER](../../docs/interface.mara.md)).

A later command implements `report::Content` for its fields and returns a `Report`. The binary prints it and exits with `Outcome::exit_status`. The outcome codes are `success` (0), `invalid-request` and `error` (1), `refused` (2), `tests-failed` (3), and `no-safe-selection` (4). A result that cannot be written exits with 1. Help and the version stay plain text, even with `--json`.

`pnpm run checks` passed all 75 cases, formatting, Clippy, and project validation. `tests/command_line.rs` runs the real executable for valid and invalid requests.

REQ-CAPABILITIES is Accepted. REQ-JSON, REQ-EXIT-STATUS, and REQ-FORMAT-VERSIONS stay in Draft because no command can yet refuse, run tests, or read a stored format. The feature list is empty until `collect` offers `child-coverage` (rpl-3qapr0).

Ruled out:

- A Git revision or the linker's build ID as the identifier. The first misses local edits, and the second can be absent.
- The parser's own exit status and message for an invalid request. It exits with 2, which means a refusal here.

### Review fixes

- Every result goes straight to file descriptor 1, so a descriptor that is not open for writing gives exit status 1.
- The object and its newline are one write. The result counts as delivered once the closing brace is written, so a parseable object always comes with the exit status of its outcome.
- A report whose own fields repeat a shared field does not serialize.
- The recovery for an unreadable executable follows the error.
- The tests compute the build identifier themselves and use a path with an apostrophe.

Ruled out: relying on the single write alone. A short write can still end between the closing brace and the newline.
