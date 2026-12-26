---
title: Select the tests that read a declaration from an included file without the extension rs
status: done
type: bug
priority: high
parent: rpl-9ybw0t
discovered_from: rpl-yn27zm
created_at: 2026-12-25T21:07:57Z
closed_at: 2026-12-25T23:27:18Z
---

`include!` can take a file without the extension `rs`. Ripple sees no Rust items there. If the file also holds a function that a test ran, an edit selects only the tests with hits in the file. A test that reads a constant from it is left out.

This does not depend on `thread_local!`. `main` at 2ef6222 has the same miss.

```rust
// src/defs.in
pub fn one() -> u8 { 1 }
const N: u8 = 1;

// src/lib.rs, without a thread local
include!("defs.in");
fn n() -> u8 { N }
#[test] fn reads() { assert_eq!(n(), 1); }
#[test] fn calls() { assert_eq!(one(), 1); }

// The variant with a thread local replaces n() with
thread_local! { static KEY: u8 = const { N }; }
```

Run `cargo ripple collect --full --json`, change `N` to 2, then run `cargo ripple select --json`.

| Binary | Fixture | Gaps | Selected after the edit | Fails in a full run |
| --- | --- | --- | --- | --- |
| `main` 2ef6222 | without a thread local | none | `calls` | `reads` |
| PR 39 at 108515c | with a thread local | none | `calls` | `reads` |

See [ADR-CHANGE-EFFECTS, REQ-UNCERTAIN-CHANGES](../docs/selection.mara.md).

- [x] Select every test that an edit to such a file can affect, for example by treating a compiled file without items as a change to its whole package.
- [x] Test both fixtures through the built binary.

## Summary of Changes

The baseline records each compiled input without the extension `rs` with the directories of the packages that compile it. The names come from the dependency files of rustc and the package that the compiler wrapper notes for each crate. `select` treats an edit to such a file as a change outside every function. It selects the tests of the package around the file and of every package that compiles it, with their dependents, besides the tests with hits.

- A new table `compiled` changes the database, so its format version is 2. Ripple refuses a baseline of version 1 and asks for a new one.
- A symbolic link on the way to a compiled file has the same packages as the file. If the link leads elsewhere, only its own path changes. A link that Git ignores keeps the `thread_local!` gap.
- Only the dependency files of the current artifacts count, matched by the inode of an output. If an artifact has no match, every record of its target counts.
- A file with hits holds code. No rule can explain it, and without a package around it the packages that compile it bound the change.
- A file without hits can be data. A rule still explains it, and without a package around it the full suite still runs. This includes the manifest of a virtual workspace.
- A manifest that a crate includes as text is no longer `harmless` when only its text differs.

The dependency file lists `include_str!`, `include_bytes!`, and `include!` alike, so data counts like source. `alpha` holds the files, `beta` compiles them, and `gamma` depends on `beta`:

| Edit | `main` c4a3343 selects | Now |
| --- | --- | --- |
| Constant in `defs.in` of `alpha`, included by both | `alpha` | `alpha`, `beta`, `calls`, `gamma` |
| Data of `alpha`, included by both | `alpha` | `alpha`, `beta`, `calls`, `gamma` |
| Data that only its own package includes | `beta`, `calls`, `gamma` | the same |
| Data that a rule with `none()` matches | nothing | the same |
| Comment in the manifest of `alpha`, included by `beta` | nothing | `alpha`, `beta`, `calls`, `gamma` |
| Constant in `shared/defs.in`, outside every package, with hits | `calls` | `beta`, `calls`, `gamma` |
| Constant in `shared/constants.in`, outside every package, without hits | full suite | the same |

Two packages without a dependency, where only `beta` compiles the file of `alpha`:

| Edit | a2e3f30 selects | Now |
| --- | --- | --- |
| A link in `alpha`, to the file or to its directory, leads elsewhere | `alpha` | both packages |
| Comment in the virtual manifest that `alpha` includes and `beta` reads when it runs | `alpha` | full suite |
| Constant in a file that `beta` compiled only in an earlier build with another feature | both packages | `alpha` |

Proof: `cargo nextest run --test included_sources` passes. Of its first 5 cases, 4 fail on `main`, and the fifth covers ordinary `rs` edits. The other 4 fail at a2e3f30. `pnpm run checks` passes.

Ruled out:

- Parsing the file as Rust. An included file can be a fragment.
- Finding `include!` in the sources to tell code from data. A macro of another crate can expand to it.
- Letting no rule explain any compiled file. A rule for a template or a README would stop working.

`rpl-g0jay3` tracks a link with the extension `rs`. Relinking to a file older than the last build does not make Cargo build again, so a refresh can then store the old result. The test writes the new target first.

The condition of `rpl-yn27zm` that keeps the `thread_local!` gap for such files stays. It is still needed if a rule matches a file whose only hits lie in the standard library.

Mara items: ADR-CHANGE-EFFECTS, ADR-BASELINE-VALUE, ADR-EVIDENCE-IDENTITY, REQ-UNCERTAIN-CHANGES.
