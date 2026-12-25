---
title: Find changes to Rust items with or without Git
status: done
type: feature
parent: rpl-9ybw0t
created_at: 2026-12-24T21:48:06Z
closed_at: 2026-12-25T08:37:08Z
---

Compare a source snapshot with the working tree. A new line above a function can shift its coverage ranges without changing the function. Identical method bodies can also belong to different types.

See [ADR-ITEM-HASHES, ADR-OPTIONAL-GIT, REQ-ITEM-CHANGES, REQ-WORKSPACE-CHANGES, REQ-UNCERTAIN-CHANGES](../../docs/selection.mara.md), [REQ-PATH-BASE](../../docs/baseline.mara.md).

- [x] Match functions and methods by identity. Compare normalized hashes and report changed, removed, new, and ambiguous items.
- [x] Exercise signature, attribute, and body changes, a moved function, a comment, duplicate bodies, a macro, and a position-sensitive input.
- [x] Check staged, unstaged, untracked, renamed, and deleted inputs in a nested workspace. Compare with a copied tree without Git and a shallow checkout without the original revision.

## Summary of Changes

Added three modules under `cargo_ripple::items`. `rust` parses one file into functions with hashes and byte spans. `changes` compares two versions of a file. `workspace` reads the inputs and compares two snapshots. Everything stays in memory.

Implements ADR-ITEM-HASHES and ADR-OPTIONAL-GIT. REQ-ITEM-CHANGES, REQ-WORKSPACE-CHANGES, REQ-UNCERTAIN-CHANGES and REQ-PATH-BASE stay Draft because test selection and baseline storage are still missing.

Proof: `pnpm run checks` passed with 22 tests, 16 of them new. A disposable probe parsed 589 files from six published crates. All 9,871 byte spans parsed again as functions. After rustfmt rewrapped the files at 70 columns, no function changed identity. 363 functions got a new hash, for example because rustfmt added braces to a closure or match arm. That reruns tests but misses nothing.

### Choices

- Code outside functions has one hash per file. An edit there is uncertain, including a new `use`.
- A new function is uncertain because existing code can resolve to it. This includes new `#[test]` functions, as the second review showed.
- A shifted function that uses an unknown macro is uncertain, since the macro could read its line. The report separates this from an explicit `line!()`.
- Git lists files only. Comparison reads content and never needs the old revision.
- A nested workspace in Git and a copy rooted at that workspace use different path bases. Comparing them returns an error.

### Limitations

- An edit to an ignored file goes unreported unless Git tracks the file or the earlier snapshot has it. Declare such inputs with the rules in REQ-INPUT-RULES.
- Selection must treat build scripts and procedural macro crates as compile-time inputs. Only `const fn` and the macro entry points are flagged here.
- A caller of a `#[track_caller]` function can observe a line shift. This is not detected.
- Known macros are matched by name. A project macro called `println` that reads its line is not detected.
- A directory link is compared by its target path. Edits behind a link that leaves the repository go unreported.
- An unknown macro in a function body can expand to an `impl` with effects elsewhere. This is not detected.

### Ruled out

- Token hashing without a syntax tree. It cannot tell a trailing comma in a call from a one-element tuple.
- Git line ranges, as ADR-ITEM-HASHES explains.

Compared `55ab5f4` with the implementation commit `e0c7ad3` in Mara. Both views were complete and reported no lost test or verification link.

## Review repairs

Two independent reviews of `c75983e` found six defects. Each has a regression test that failed on that code and passes now.

- Methods that swap bodies between `#[cfg(unix)] impl S` and `#[cfg(windows)] impl S` are now ambiguous. Each function carries a digest of its enclosing module attributes and `impl` or `trait` headers. Identities are unchanged.
- `Uncertainty::Resolution` reports a function whose receiver, visibility, or `cfg` differs, since unchanged code can start to call it. The review found the receiver case. rustc confirmed the same switch when a private method becomes `pub`.
- `std::column!()` is tracked from the start of its path, as rustc reports it.
- A submodule or embedded repository supplies the files that its own Git lists, including ignored files that it tracks. Recursion only enters a repository found at exactly the listed path, so links back to a parent end.
- A `CACHEDIR.TAG` counts only if it is a regular file. A pipe no longer blocks the capture.
- `functions_at` returns nothing for an empty range.

Proof: `pnpm run checks` passed with 28 tests, 6 of them new. The 22 earlier tests still pass. Their assertions are unchanged. This implements ADR-ITEM-HASHES and ADR-OPTIONAL-GIT and extends the checks for REQ-UNCERTAIN-CHANGES and REQ-WORKSPACE-CHANGES, which stay Draft.

### Limitations of the repairs

- Rewriting `&self` as `self: &Self` counts as a receiver change.
- Other signature edits, such as parameter types, are reported only as a change to the function.
- Without Git at the root, a nested repository is still listed by its ignore rules. An ignored file that it tracks counts only if the earlier snapshot has it.
- A submodule whose `.git` file is broken makes the capture fail with the Git error.

### Ruled out

- Adding the `cfg` to the qualified name. It would change identities whenever a condition is edited.
- Falling back to the directory walk when Git fails in a submodule. It would silently hide tracked files.

## Second review repairs

A review of `12342d2` found four more defects. Each regression test failed on that code and passes now.

- Moving a macro user past `#[cfg_attr(unix, macro_use)] mod macros;` is now `Uncertainty::MacroScope`, nested `cfg_attr` included. rustc returned 1 before the move and 2 after it. A module in its own file always counts, because rustc showed the same switch when that file starts with `#![macro_use]`.
- The `cfg` and `cfg_attr` attributes on a receiver are part of the resolution evidence. With `#[cfg(windows)] &self` on Linux, rustc called the trait method. With `#[cfg(unix)] &self`, it called the inherent one.
- New and changed tests report `AddedFunction` and `Resolution` like other functions. In the MIR from `rustc --test`, a new `#[test] fn prepare()` replaced the helper that `use super::*` had supplied. `Function::is_test` had no other use and is gone.
- A pipe used as an ignore file no longer blocks the capture. It supplies no rules, and the other `.gitignore` files still apply. This covers `.gitignore`, `.git/info/exclude` and `core.excludesFile`. Git blocks on all three, so Ripple looks for pipes first and then lists without `--exclude-standard`. The walk without Git reads only regular `.gitignore` files and none above its root.

Proof: `pnpm run checks` passed with 41 tests, 5 of them new. One earlier assertion changed: a new `#[tokio::test]` function now expects `AddedFunction`. The old and new code listed the same files in four local repositories and in four copies without Git. The search for pipes added up to about 30 ms per capture. This extends the checks for REQ-UNCERTAIN-CHANGES, REQ-WORKSPACE-CHANGES and ADR-OPTIONAL-GIT. The requirements stay Draft.

### Limitations of the second repairs

- Moving a macro user past any `mod name;` is uncertain, even if that module exports no macros.
- Adding a test makes its file uncertain. Selection decides how far to widen.
- While a pipe replaces an ignore file in Git, rules from `.git/info/exclude` and `core.excludesFile` do not apply. More files count as inputs.
- A pipe created between the search and the Git listing can still block.
- Without Git, a `.gitignore` that is a symbolic link supplies no rules. Git ignores such links too.

### Ruled out in the second repairs

- Checking for pipes while keeping the `ignore` crate's walker. It also opens every `.gitignore` above the root.
- Searching for pipes only in directories that the ignore rules keep. Any difference from Git's matching could leave a pipe unseen.

## When a function becomes callable

Two tests failed at `c939c89` because Ripple reported only a body or signature change. Moving a condition from a private method to its receiver can make the method callable as an associated function. The fingerprint now groups the receiver separately, so a private method’s empty visibility cannot erase that boundary. Removing `#[test]` can also expose a function in an ordinary build and shadow a glob import. The fingerprint now records the test attribute.

`pnpm run test` ran 43 cases. The original code failed only those two, and both now report `Uncertainty::Resolution`. All 43 passed in the test run after the change.
