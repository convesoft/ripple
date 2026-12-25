---
title: Count the order of nextest setup scripts in the context
status: todo
type: bug
parent: rpl-9ybw0t
discovered_from: rpl-a2tk9x
created_at: 2026-12-25T18:01:33Z
---

Nextest runs setup scripts in the order in which the configuration defines them. Ripple sorts the keys of each table before it computes the digest for `nextest-profile`, so a changed order leaves the baseline compatible. A script that depends on an earlier one can then prepare other data for the tests.

Reproduction with nextest 0.9.152: collect a baseline with `[scripts.setup.a]` before `[scripts.setup.b]`, both used by the profile. Swap the two tables. `cargo ripple status` still says `usable`, but `cargo nextest run` starts `b` before `a`.

See [ADR-CONTEXT-INPUTS, REQ-CONTEXT](../docs/baseline.mara.md).

- [ ] Make the order of the setup scripts part of `nextest-profile`, for the repository's configuration and for tool configurations.
