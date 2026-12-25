---
title: Count the executable bit of a declared runtime file as part of its input
status: done
type: bug
tags:
  - maintainer
discovered_from: rpl-q4gfrw
created_at: 2026-12-25T13:52:30Z
closed_at: 2026-12-25T14:02:41Z
---

The context records a declared `runtime` file such as `tools/schema` by its content alone. The workspace snapshot also records its executable bit. If only the bit changes, the context stays equal, so by [ADR-CHANGE-EFFECTS](../docs/selection.mara.md) the path is `harmless` and selects no test. A test that starts the program can fail now.

This changes the value of a context input, so it needs the maintainer's approval with ADR-DECLARED-INPUTS.

- [x] Decide whether `runtime:<name>` covers the executable bit of a file inside the reported root.
- [x] Test that removing the bit no longer yields an empty selection.

## Summary of Changes

The lead decided that `runtime:<name>` stays a digest of the content alone, so no context value changes. Instead, a declared `runtime` file is not among the files that the context read. If only its executable bit changes, the path is unexplained: it selects its package, or the full suite outside every local package. A rule can explain it. ADR-CHANGE-EFFECTS says so.

Proof: `the_executable_bit_of_a_declared_file_counts` in `tests/selection.rs`, and `pnpm run checks`.

Ruled out: adding the bit to the digest, which would change a persisted context input and make stored baselines incompatible.
