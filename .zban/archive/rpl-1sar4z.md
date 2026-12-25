---
title: Select nextest cases by changed path and filterset
status: done
type: feature
parent: rpl-9ybw0t
blocked_by:
  - rpl-v11pe5
  - rpl-nwdd6v
created_at: 2026-12-24T21:48:51Z
closed_at: 2026-12-25T10:25:35Z
---

Mara needs to select host tests for changes to browser and Node inputs. It also names tests that stop a subprocess before the child can write a profile.

See [REQ-INPUT-RULES, REQ-TEST-SCOPE, RISK-INDIRECT-INPUTS](../docs/selection.mara.md), [REQ-FORMAT-VERSIONS](../docs/interface.mara.md).

- [x] Match path globs against changed paths at the reported root. Verify whole binaries and named tests with a real nextest inventory.
- [x] Combine rule matches without duplicates. Verify that a rule adds a test with no hits and cannot override the requested suite.
- [x] Test both sides of a rename in a nested workspace. Report invalid rules with the field and the correction.

## Shared contracts

Read the rules from `[workspace.metadata.ripple]` as [ADR-CARGO-METADATA](../docs/interface.mara.md) describes. Own the configuration format version.

## Summary of Changes

Added `cargo_ripple::config`. `Configuration::read` takes the `ripple` table from `cargo metadata` and owns `CONFIGURATION_VERSION`, which is 1. `Configuration::matches` compares changed paths with the globs and returns the paths and eligible tests of each rule that applies. `TestSuite::matching` asks nextest which tests of the requested build satisfy a filterset and keeps the eligible ones.

Implements REQ-INPUT-RULES, now Accepted, and ADR-CARGO-METADATA. Extends REQ-TEST-SCOPE, REQ-PATH-BASE and REQ-FORMAT-VERSIONS, which stay Draft because later issues supply the rest.

Proof: `pnpm run checks` passed with 74 tests. The 6 in `tests/path_rules.rs` are new and use the installed Cargo and nextest.

### Choices

- `*` also matches `/`, as in cargo-affected. A narrower meaning could silently lose tests when a project moves its rules.
- `[package.metadata.ripple]` is an error in a workspace with several crates, or next to the workspace table. Ignoring either table would drop its rules.
- Globs that no changed path can match are errors. Examples are `web/`, `./web/**` and `!web/**`.
- Nextest lists the tests once for each rule that applies, so a report can tie each test to its rule and paths.

### Limitations

- An invalid filterset goes unnoticed until a changed path matches its rule. Then selection fails with the field and nextest's message.
- Nextest accepts a `test()` predicate that names no test. The rule then reports an empty set of tests.
- A Git-ignored file is an input only if Git tracks it or the earlier snapshot has it. A rule cannot see other ignored files change.

### Ruled out

- Adding the rule's `-E` to the user's filters. Nextest runs the union, which would widen the requested suite.
- Serde's `deny_unknown_fields`. Its type errors do not name the field.

## Review fixes

A review found accepted globs that silently matched less than they said. `config/globs.rs` now keeps globset for the syntax and replaces its matching.

- Each brace alternative is a glob of its own, up to 1000 per entry. `{web/,scripts/}` and `{./web/**,x}` are errors that name the alternative. `web/{**,x}` and `web/app{,.min}.js` now match what they say.
- `?` and character classes match one Unicode character. A sequence of bytes that is not UTF-8 counts as one character.
- A glob is an error if no normalized path matches it, however it is written. Examples are `[.]/web`, `web[/]` and `\./web`.
- Named classes such as `[[:alpha:]]` are errors, since globset limits them to ASCII.

Proof: two new tests in `tests/path_rules.rs` failed before the fix. A unit test in `config/globs.rs` compares the accept or reject decision with every short normalized path.

Ruled out: checking the text of each alternative alone. It misses escapes and classes that stand for `.` or `/`.

Still accepted, since a file could have the name: a directory without `/**`, `web\app.js`, Git-ignored paths, and a name in another Unicode normalization form.

## Smaller pattern syntax

This replaces the glob handling described above. A second review still found accepted globs that matched the wrong paths. Both rounds had assumed that Ripple should support the whole glob language and repair globset. `config/pattern.rs` replaces `config/globs.rs` with a syntax that has two wildcards:

- `*` matches any run of characters, including `/`.
- `**` is always a whole component and matches any number of components, including none.
- `?`, `[`, `]`, `{`, `}` and `\` are errors. So are an empty pattern, an empty component, `.` and `..`.
- Everything else is literal, `!` included. Paths are compared as bytes.

The direct dependencies on globset, regex-automata and regex-syntax are gone. In globset, `web/**` does not match `web` itself, and no option changes that, so Ripple has its own short matcher.

REQ-INPUT-RULES is Draft again. Its text says that `?` matches `/`, which this syntax rejects. The maintainer has not yet approved new text. The PR proposes it.

Proof: `pnpm run checks`. A unit test compares the matcher with an independent reference for every pattern and path of up to five parts from a small alphabet, including a byte that is not UTF-8. Two deliberate faults in `**` made it fail. Mara's two rules parse and match the paths they list.

Ruled out: expanding braces, translating globset's expressions to Unicode, and decoding paths before matching.
