---
title: Notice a changed variable that a build script names with rerun-if-env-changed
status: done
type: bug
related:
  - rpl-d90dkr
discovered_from: rpl-y45s6q
created_at: 2026-12-25T23:29:29Z
closed_at: 2026-12-26T13:35:35Z
---

A build script can generate code from an environment variable and name it with `rerun-if-env-changed`. The context holds only the variables that the user declares under `environment`, as [ADR-CONTEXT-INPUTS](../docs/baseline.mara.md) says. So Ripple selects nothing after such a variable changes, although Cargo runs the script again.

Reproduction in a single crate with Git, with `target/` and `Cargo.lock` ignored:

```rust
// build.rs
fn main() {
    println!("cargo::rerun-if-env-changed=KEY");
    println!("cargo::rerun-if-changed=build.rs");
    let made = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("made.rs");
    std::fs::write(made, format!("pub const KEY: u8 = {};", std::env::var("KEY").unwrap())).unwrap();
}
// src/lib.rs
include!(concat!(env!("OUT_DIR"), "/made.rs"));
#[test] fn reads() { assert_eq!(KEY, 1); }
```

`KEY=1 cargo ripple collect --full` stores a baseline. `KEY=2 cargo ripple select` then selects 0 tests, and `KEY=2 cargo nextest run` fails `reads`.

`ScriptInputs::add` in `crates/cargo-ripple/src/build/output.rs` already reads the output of each script, so it can collect the names too. A value can be a secret, so store only a digest.

- [x] Decide whether a changed value makes the baseline incompatible or selects the package of the script.
- [x] Test it through the built binary.

## A variable that names the file to read

A review found a second form, reproduced in the same single crate. The script names both the variable and the file that it chooses, and Git ignores `*.hidden`:

```rust
println!("cargo::rerun-if-env-changed=INPUT_NAME");
let name = std::env::var("INPUT_NAME").unwrap();
println!("cargo::rerun-if-changed={name}");
let value = std::fs::read_to_string(&name).unwrap();
```

`a.hidden` holds `1` and `b.hidden` holds `2`. `INPUT_NAME=a.hidden cargo ripple collect --full` stores a baseline. `INPUT_NAME=b.hidden cargo ripple select` then selects 0 tests, and `INPUT_NAME=b.hidden cargo nextest run` fails `reads`. The baseline knows only `a.hidden`, which did not change, so tracing files cannot close this gap.

- [x] Test this form too.

## Summary of Changes

A changed value of a variable that a local build script names with `rerun-if-env-changed` makes the baseline incompatible. No path changed, and the script can then read a file that the baseline does not know, so nothing narrower is safe. The context holds each name as `build-env:<name>`, with a digest of the value or `unset`. `ScriptInputs::add` collects the names from the output that Cargo keeps. `status`, `select`, `run`, and `collect --diff` compare the names in the baseline with the environment now, and each collection replaces them. The database format did not change.

The value is the one that Cargo 1.100.0 compares, read in its source (`LocalFingerprint::from_env`, `env_config`) and confirmed with real runs: a forced `[env]` entry, then the process, then any other entry. A value that is not UTF-8 is the exception. Cargo takes it for unset, and Ripple tells the two apart.

Proof: `pnpm run checks` passed. `reference_selection` first failed on the stale `known-miss` key of "variable that a build script names", and passes without it. `build_scripts` covers both forms, unset, empty and unchanged values, a refresh, a comparison with real Cargo, and that no output and no baseline holds the value.

Two tests that interrupt a selection used a variable that their build script named, and relied on this gap to reach the build. Their scripts no longer name it. Cargo runs them again because the test edits their package.

Ruled out:

- Selecting the package of the script. It cannot cover the second form.
- Storing the names with the other script inputs. That needs a new database format.
- Reusing `env:<name>`. Its digest covers the whole `[env]` entry, so it differs where Cargo sees the same value.

Scripts of registry and Git dependencies remain open in rpl-cebm7m.

Mara items: ADR-CONTEXT-INPUTS, REQ-CONTEXT, ADR-CHANGE-EFFECTS
