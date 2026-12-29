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

Every source of the value counts, as the section on the second review says. The first two versions compared the value that Cargo gives the script.

Proof: `pnpm run checks` passed. `reference_selection` first failed on the stale `known-miss` key of "variable that a build script names", and passes without it. `build_scripts` covers both forms, unset, empty and unchanged values, a refresh, a comparison with real Cargo, and that no output and no baseline holds the value.

Two tests that interrupt a selection used a variable that their build script named, and relied on this gap to reach the build. Their scripts no longer name it. Cargo runs them again because the test edits their package.

Ruled out:

- Selecting the package of the script. It cannot cover the second form.
- Storing the names with the other script inputs. That needs a new database format.
- Reusing `env:<name>`. A user can declare the same variable, and the report must say which of the two inputs changed.

Scripts of registry and Git dependencies remain open in rpl-cebm7m.

Mara items: ADR-CONTEXT-INPUTS, REQ-CONTEXT, ADR-CHANGE-EFFECTS

## Fixes after the first review

The section on the second review replaces the first two fixes. The one on the third review removes the private directories of the third.

A review found three ways to miss a change. Real runs of Cargo 1.100.0 and its source (`EnvConfigValue::resolve`, `LocalFingerprint::from_env`) confirmed how Cargo behaves.

- A `relative` entry of `[env]` compared equal to the literal text `<root>/foo`, and unequal to `$PWD/foo`, which is what Cargo makes of it. Ripple now compares the value that the script sees. The digest marks a path below the reported root by its form, so no text can equal it, and two checkouts still agree.
- `CARGO_ENV_<NAME>` replaces an `[env]` entry and drops its `force`. Ripple ignored this, found while looking for more cases of the first kind. If such a variable is set, the digest covers every source.
- Cargo takes a value that is not UTF-8 for an unset one. It reused the output of the script in both directions, so a refused collection could also spoil the next one with the variable unset. A collection now stops after the build with `unknown-inputs`, before a test runs, and keeps the baseline. Builds with such variables get a private directory of their own. `status`, `select`, and `run` find the baseline incompatible.

A wrapper in `CARGO` that changes a named variable stays a limit, recorded in ADR-CONTEXT-INPUTS.

Each fix has a test in `build_scripts` that failed before it: `a_variable_counts_as_changed_exactly_if_cargo_runs_the_script_again`, `a_variable_in_place_of_an_entry_hides_no_change`, and `no_evidence_is_collected_under_a_value_that_is_not_utf8`. `a_relative_entry_that_a_script_names_agrees_in_two_checkouts` passed before and guards the copied baseline.

Ruled out:

- Refusing every collection while any variable is not UTF-8. Most such variables have nothing to do with a build script.
- Deciding whether `CARGO_ENV_<NAME>` or the entry wins. That depends on whether `--config` sets the entry.

## Simpler rule after the second review

The second review found another missed test: Cargo keeps the exact spelling of `[env]` keys, so `CARGO_ENV_lower` replaces an entry `lower`, and Ripple looked for `CARGO_ENV_LOWER`. Every version so far worked out the value that Cargo gives the script. Ripple no longer does.

- `build-env:<name>` digests the variable of the process alone. `cargo-configuration` and `options` already held every `[env]` entry with `force` and `relative` and every `CARGO_ENV_*` variable, so nothing has to match names. A change to one source makes the baseline incompatible, even if the script sees the same value.
- The text `<root>/a` in a value no longer looks like a path below the root, in every input. Two checkouts still agree.
- A `CARGO_ENV_*` value that is not UTF-8 no longer looks like the text that stood for it.
- A collection also refuses a named variable that is not UTF-8 if a forced entry wins over it.

Tests in `build_scripts` that failed before: `a_variable_counts_as_changed_whenever_cargo_runs_the_script_again`, `a_variable_in_place_of_an_entry_hides_no_change`, `a_replacement_that_is_not_utf8_differs_from_its_text_form`, and the last case of `no_evidence_is_collected_under_a_value_that_is_not_utf8`. `the_text_of_the_placeholder_differs_from_a_path_below_the_root` guards the digests.

The first of them no longer demands that Ripple agrees with Cargo when nothing changed for the script. It demands that every rerun of Cargo is noticed.

Ruled out:

- Matching each named variable with its entries and `CARGO_ENV_*` variables. The inputs above hold all of them anyway, and a wrong match loses tests.

## No second build directory after the third review

The third review found one more missed test and two ways to delete files of the user.

- `CARGO_ENV_APP_LINKER="sub/tool"` and `"$PWD/sub/tool"` had one digest, because every variable that ends with `_LINKER` or `_RUNNER` counted as a program path. Now only the `CARGO_TARGET_*` and `CARGO_HOST_*` variables do. The table of settings had the same slip for `target.<triple>.<links>.linker` and `runner`, which Cargo passes to dependent scripts as given. `a_name_that_ends_like_a_program_setting_holds_no_path` covers all four and failed for each before.
- The emptied directory `build-<hash>-not-utf8` followed a link at its own place, and could delete a baseline placed inside it. The directory, the emptying, and the refusals that protected it are gone. Ripple deletes nothing new.
- A collection still stops before any test if a script names a variable that is not UTF-8. The refusal now names the private build directory and says to delete it before the next collection. `no_evidence_is_collected_under_a_value_that_is_not_utf8` follows that advice. `a_variable_that_no_script_names_changes_nothing_if_it_is_not_utf8` covers the other variables.

Limit: a refused, interrupted, or failed collection under such a value leaves output that Cargo reuses once the variable is unset, as in Cargo's own target directory. ADR-CONTEXT-INPUTS records it.

Ruled out: a private directory for these builds. It must be emptied before each build, which deletes what a link or a baseline placed there leads to.
