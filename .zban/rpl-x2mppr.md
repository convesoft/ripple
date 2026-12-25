---
title: A declared file in the target directory can lose its executable bit unnoticed
status: todo
type: bug
discovered_from: rpl-hpkbb3
created_at: 2026-12-25T21:09:09Z
---

The value of a declared file is a digest of its content. The executable bit is not part of it. For a file of the checkout, the workspace comparison reports a change of the bit. Files in the target directory are not part of that comparison, so `chmod -x target/tool-1.0/tool` goes unnoticed there, although a test that starts the tool then fails. The value of a declared directory holds the bits already.

See [ADR-DECLARED-INPUTS](../docs/interface.mara.md) and `runtime` in `crates/cargo-ripple/src/baseline/current.rs`.

- [ ] Record the executable bit of a declared file that no workspace comparison covers, or state the limit.
- [ ] Prove it with a test that changes only the bit.
