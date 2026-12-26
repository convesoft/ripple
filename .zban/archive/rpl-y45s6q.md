---
title: Select the tests of a package whose build script reads a changed file
status: done
type: bug
priority: high
parent: rpl-9ybw0t
related:
  - rpl-d90dkr
discovered_from: rpl-yn27zm
created_at: 2026-12-25T21:08:04Z
closed_at: 2026-12-26T07:55:38Z
---

A build script can read a file outside its package and generate code from it. An edit to that file selects at most the tests of the package that holds it. The tests of the package with the build script are left out, although Cargo runs the script again.

This does not depend on `thread_local!`. `main` at 2ef6222 has the same miss.

The workspace has the members `app` and `one`, without a dependency between them. `one` has the test `other`. `app/build.rs` emits `cargo::rerun-if-changed` for the input and writes `OUT_DIR/made.rs`:

```rust
// Generated, without a thread local
pub const KEY: u8 = 1;
// Generated, with a thread local
thread_local! { pub static KEY: u8 = const { 1 }; }

// app/src/lib.rs, or KEY.with(|k| *k) for the thread local
include!(concat!(env!("OUT_DIR"), "/made.rs"));
#[test] fn reads() { assert_eq!(KEY, 1); }
```

Run `cargo ripple collect --full --json`, change the value in the input from 1 to 2, then run `cargo ripple select --json`. `reads` fails in a full run in every row.

| Input of `app/build.rs` | `main` 2ef6222, without a thread local | PR 39 at 108515c, with a thread local |
| --- | --- | --- |
| `one/value.txt`, read as text | no gap, selects `other` | no gap, selects `other` |
| `one/helper.rs`, a module of the script through `#[path]` | no gap, selects nothing | keeps the gap, selects `reads` |
| `one/src/input.rs`, tracked, read as text | no gap, selects nothing | no gap, selects nothing |
| `app/value.txt`, ignored by Git | no gap, selects nothing | no gap, selects nothing |

`rpl-d90dkr` covers a local library that a build script calls. See [ADR-CHANGE-EFFECTS, REQ-UNCERTAIN-CHANGES](../docs/selection.mara.md). [ADR-BASELINE-VALUE](../docs/baseline.mara.md) names this limit.

- [x] Decide which inputs to trace. Cargo records what `rerun-if-changed` names, and the compiler records the modules of the script.
- [x] Decide what to do about an input that Git ignores, since no baseline holds its content.
- [x] Test the four inputs through the built binary.

## Summary of Changes

After the instrumented build, a collection reads the kept output of each build script for `rerun-if-changed` and rustc's dependency file for the modules of the script. The baseline stores these paths for each package, with a digest of each such file that no listing holds. A changed input selects the package of the script and its dependents with the cause `compile-time`, in addition to what the path selected before.

The database format is version 2, which also holds the table `compiled` from `rpl-1daw9m`. This change adds the tables `script` and `unlisted`. Move an older baseline away and collect again.

| Edited input | `main` c4a3343 selects | Now also selects |
| --- | --- | --- |
| `one/value.txt`, read as text | tests of `one` | all of `app` |
| `one/helper.rs`, module through `#[path]` | nothing | all of `app` |
| `one/src/input.rs`, read as text | nothing | all of `app` |
| `app/value.txt`, ignored by Git | nothing | all of `app` |

Proof: `cargo nextest run -p cargo-ripple --test build_scripts`. The 9 tests of the first version failed on c4a3343. All 15 tests pass now, after a merge with `main` at cb84c99.

A review of 2583b51 found four more cases that left out a failing test, and one that selected too much. Each has a test in `tests/build_scripts.rs` that failed on 2583b51 and passes now:

| Case | Now |
| --- | --- |
| A comment in a Rust file that the script reads with `include_str!` | Any change counts, except in the source file of the script itself. rustc lists text and modules alike. |
| Records of an earlier build with other features | Only the record of the program from this build counts. |
| A retargeted link on the way to an input | Every link on the way is an input too. |
| A named path that appears, disappears, or becomes a directory | The baseline stores that a named directory exists. |
| A commit, if a script names files under `.git` | A path rule decides for the files that a script names. |

Implements ADR-CHANGE-EFFECTS, REQ-UNCERTAIN-CHANGES, ADR-COLLECTION-INPUTS, and ADR-BASELINE-VALUE.

Ruled out:

- Running or wrapping build scripts. Cargo already keeps what they name.
- Storing ignored files among the inputs. They would stay inputs after the script stops naming them, and a test that writes one would stop the collection.
- Selecting the package for each Rust edit if the script names no path. Every edit in such a package would select all of it. `rpl-1zfnmr` tracks this limit.
- Leaving out comments in a module of the script. Nothing tells a module from the text of `include_str!`.
- Letting a rule decide for code that the script compiles. No rule does that for other Rust code.
- Giving the new reason to every test with hits in the file. An edit to one function would then select all tests that ran code in the file.

`rpl-5pmrm6` tracks variables from `rerun-if-env-changed`.
