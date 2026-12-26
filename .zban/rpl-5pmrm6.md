---
title: Notice a changed variable that a build script names with rerun-if-env-changed
status: todo
type: bug
related:
  - rpl-d90dkr
discovered_from: rpl-y45s6q
created_at: 2026-12-25T23:29:29Z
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

- [ ] Decide whether a changed value makes the baseline incompatible or selects the package of the script.
- [ ] Test it through the built binary.

## A variable that names the file to read

A review found a second form, reproduced in the same single crate. The script names both the variable and the file that it chooses, and Git ignores `*.hidden`:

```rust
println!("cargo::rerun-if-env-changed=INPUT_NAME");
let name = std::env::var("INPUT_NAME").unwrap();
println!("cargo::rerun-if-changed={name}");
let value = std::fs::read_to_string(&name).unwrap();
```

`a.hidden` holds `1` and `b.hidden` holds `2`. `INPUT_NAME=a.hidden cargo ripple collect --full` stores a baseline. `INPUT_NAME=b.hidden cargo ripple select` then selects 0 tests, and `INPUT_NAME=b.hidden cargo nextest run` fails `reads`. The baseline knows only `a.hidden`, which did not change, so tracing files cannot close this gap.

- [ ] Test this form too.
