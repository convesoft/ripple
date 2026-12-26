---
title: Count the order of nextest setup scripts in the context
status: done
type: bug
parent: rpl-9ybw0t
discovered_from: rpl-a2tk9x
created_at: 2026-12-25T18:01:33Z
closed_at: 2026-12-26T13:21:39Z
---

Nextest runs setup scripts in the order in which the configuration defines them. Ripple sorts the keys of each table before it computes the digest for `nextest-profile`, so a changed order leaves the baseline compatible. A script that depends on an earlier one can then prepare other data for the tests.

Reproduction with nextest 0.9.152: collect a baseline with `[scripts.setup.a]` before `[scripts.setup.b]`, both used by the profile. Swap the two tables. `cargo ripple status` still says `usable`, but `cargo nextest run` starts `b` before `a`.

See [ADR-CONTEXT-INPUTS, REQ-CONTEXT](../docs/baseline.mara.md).

- [x] Make the order of the setup scripts part of `nextest-profile`, for the repository's configuration and for tool configurations.

## Summary of Changes

The order in which a configuration file defines its setup scripts is now part of `nextest-profile`, for the repository's file and for tool configurations. `src/baseline/current.rs` digests `[scripts.setup.<name>]`, or the old `[script.<name>]`, as a list in the order of the file. `toml` keeps that order through its feature `preserve_order`. Every other digest still sorts the keys of its tables, because `serde_json` does. A baseline of a workspace with setup scripts becomes incompatible once. ADR-CONTEXT-INPUTS states the rule.

What nextest 0.9.152 does, from real runs and its source:

- It starts the scripts in the order of their definition. Neither the order in `setup = [...]` nor that of the `[[profile.*.scripts]]` rules changes it. Both are arrays, whose order the digest already held and still holds.
- The old table name still works. One file with both names is an error.
- The scripts of tools start before those of the repository, the last `--tool-config-file` first. Scripts under the old name start after all others. The digest lists the files in the order of the options and holds the table names, so it covers this.
- A script whose first table is one below it, such as `[scripts.setup.a.junit]`, takes the place of its own table. The `toml` parser gives the same order.
- The source keeps overrides in arrays, whose order the digest already held. It looks up profiles, test groups, and wrapper scripts by name.

Proof: `pnpm run checks` passes. Without the fix, `only_the_order_of_the_setup_scripts_counts` fails. With the fix, `reference_selection` failed on the stale `known-miss` key, with the outcome `full-suite`, and passes without the key. The harness already treated an incompatible baseline as every test selected.

Ruled out: reading the order from a second parse with `toml_edit`. It gives the same order but needs more code.
