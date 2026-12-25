---
title: Attribute executable coverage to individual nextest attempts
status: done
type: feature
parent: rpl-9ybw0t
blocked_by:
  - rpl-v11pe5
  - rpl-wy2n1n
  - rpl-nwdd6v
created_at: 2026-12-24T21:48:06Z
closed_at: 2026-12-25T09:17:06Z
---

Mara tests start the same executable with different arguments. Ripple needs the code each test exercised, including code in a copied executable.

See [ADR-NEXTEST, ADR-EXACT-EXECUTION, REQ-ATTRIBUTION, REQ-COLLECTION-RESULTS, REQ-EXECUTED-SET, RISK-LOST-CHILD](../../docs/collection.mara.md).

- [x] Use the collection runner to isolate profile files for concurrent attempts and retries. Pass discovery calls through.
- [x] Map hits from the test and its descendants to Rust items. Show that two commands in the same executable yield distinct coverage. Check a copied executable and a shared library.
- [x] Reconcile attempts with the expected inventory. Diagnose a conflicting runner, a wrapper that bypasses collection, and a missing result.

- [x] Exercise a missing test, an extra test, and a same-count substitution across binaries. Check both reported differences. A retry of the same identity must remain a separate attempt of one case.

## Summary of Changes

`collection::collect` runs a `TestPlan` once and returns the coverage of every nextest attempt in memory. `BuildConfig::nextest` gives discovery and execution the same build, environment and Cargo options.

- `cargo-ripple` doubles as a private target runner, started through a link named `ripple-target-runner`. It gives each attempt its own profile directory, restores the user's variables and replaces itself with the test. Discovery calls pass through. The public command is unchanged.
- Results come from nextest's JUnit report. `collect` compares the plan, the report and the runner's records. `CollectError` names missing, unexpected, bypassed and unreported tests and keeps the failed ones.
- Build IDs in the profiles show which programs ran. LLVM's source regions map to `ItemId` values through `RustSource::functions_at`.
- `AttemptCoverage` separates recorded, incomplete, missing and unusable coverage. Only `Recorded` can support leaving a test out.

Mara: added ADR-RUN-EVIDENCE and ADR-BUILD-IDS. REQ-ATTRIBUTION is Accepted. REQ-EXECUTED-SET stays Draft because `run` does not exist. REQ-COLLECTION-RESULTS stays Draft because nothing publishes a baseline. Both have tests for the part built here.

Proof: uncached `pnpm run checks` passed with 59 tests, 5 of them new in `crates/cargo-ripple/tests/coverage_collection.rs`. They use real Cargo, nextest 0.9.152 and LLVM on disposable workspaces. Eleven deliberate faults each failed at least one of the new tests. They include shared attempt directories, skipped comparisons, an accepted stale report and a library counted as a program.

Ruled out:

- Nextest's libtest JSON as evidence. It repeats names across a library and an executable and needs an experimental variable that tests inherit.
- Replacing a user's target runner. Nextest prefers Ripple's `--config` value and drops the other without notice, so collection stops first.
- Parsing nextest's message about its target runner. A changed wording would hide a conflict.

Limits:

- Collection stops if Cargo configures a target runner for the tested platform or a wrapper script bypasses Ripple's runner.
- With fail-fast, a failed test cancels others. They count as missing and no coverage is returned. Pass `--no-fail-fast` to collect them.
- One corrupt profile makes the whole attempt unusable. rpl-1mt9y0 covers recovery.
- RISK-LOST-CHILD remains. A lost child goes unnoticed if the test process left a profile.
- Stress runs are rejected as a mismatch.
- An interrupted collection leaves its private directory under `target/ripple`.
- Only Linux x86-64 was tested, without `--target`.

## Review fixes

Two extended integration tests failed at `ab93707`. The first starts another test in the same binary and then replaces the parent with a different instrumented program. The child supplies the expected build ID, and the replacement has the original process ID. Merging their profiles had hidden the missing parent. Ripple now requires both identifiers in a profile from the test process and returns `Incomplete` with the known hits when the parent is missing.

The second passes `-vPchild` to nextest. Ripple now reads the same inherited JUnit file as it does for `-P child`. Matching any `P` in a short option would misread package or feature names.

All 59 cases passed after both changes. A separate disposable check ran identically named tests in a package’s library and executable. Each result contained only its own functions and test binary.

Three regressions failed at `23d9818` and passed after the fixes. The full suite now has 60 cases.

- Ordinary nextest used a runner under `cfg(not(debug_assertions))` that collection silently displaced. Ripple now evaluates runner conditions with `target-spec` against the platforms in the nextest inventory. Asking rustc for its debug build flags gave a different answer.
- An existing copy of a remapped source file fell outside the build inputs. Ripple keeps the unresolved hit in `unmapped`. File existence alone cannot identify external code.
- A test replaced itself with another test from the same binary. The PID and build ID matched, but LLVM reported zero calls to the named test function. Ripple marks the attempt incomplete and retains the helper’s hits. This check needs a matching function symbol. An exec that runs the same test again can still leave indistinguishable evidence.

A further regression at `265ae5c` showed that a hit in `app::read` could hide a missing `calls::read` test. Discovery now keeps nextest’s binary name and coverage checks the fully qualified function. A zero count for that function makes the result incomplete, even if another symbol with the same full name ran. The reverse check confirms that an unused `app::rename` leaves a valid `calls::rename` result intact. The original implementation failed one of 60 cases. All 60 passed with the correction.
