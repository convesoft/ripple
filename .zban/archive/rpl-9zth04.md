---
title: Refresh affected coverage without discarding earlier evidence
status: done
type: feature
parent: rpl-9ybw0t
blocked_by:
  - rpl-ebp9en
created_at: 2026-12-24T21:48:51Z
closed_at: 2026-12-25T15:00:52Z
---

An incremental collection can rerun only tests that already lack coverage. The caller needs to know whether the refresh stored anything, succeeded unchanged, or refused to replace the baseline.

See [ADR-EXPLICIT-COLLECTION, REQ-DIFF-COLLECTION, REQ-EXECUTED-SET](../docs/collection.mara.md), [ADR-REFRESH-POINT, REQ-REFRESH-OUTCOME, REQ-PUBLISH-BASELINE](../docs/baseline.mara.md), [REQ-EXIT-STATUS](../docs/interface.mara.md).

- [x] Run `cargo ripple collect --diff` over successive changes. Check updated coverage, preserved hashes for untouched tests, filtered tests, and confirmed removals.
- [x] Separate the revision checked from the revisions used for coverage. Check an equivalent refresh without Git.
- [x] Distinguish a refresh of unchanged gaps from a write with gaps, a new loss of coverage, a test failure, and a refusal. Verify the reported baseline identity and preserved data after failures.

- [x] Start at A. At B, change an input outside Rust coverage and refresh. Retain an unaffected test from A. At B and after a narrow edit at C, verify that the input from B no longer widens selection. Repeat without Git.
- [x] Force a full collection with an input whose impact cannot be bounded. Require the report to name the path. On failure, verify that both the comparison point and previous coverage survive.
- [x] Check an empty plan and unchanged known gaps. Require status 0 and a current comparison point without rewriting the origins of untouched coverage. Refuse a filter that omits an affected test.

- [x] Under a profile that excludes the performance binary, refresh a single case with a namesake in another binary. Compare the plan with nextest's report. For an unexpected or missing case, verify that the previous snapshot remains byte-for-byte intact.

- [x] Reproduce [RISK-STALE-INVENTORY](../docs/background.mara.md). Compare a filtered, a skipped, and a deleted binary. Verify that only confirmed removals lose stored coverage. A renamed binary must refresh without passing its stale ID to nextest.

## Summary of Changes

`cargo ripple collect --diff` refreshes the affected tests of a compatible baseline. One plan gives each eligible or stored test one verdict: rerun, retain, remove, or hidden. `collect --full` uses the same plan without stored tests. A hidden test refuses the whole refresh. An incompatible baseline or an unbounded change runs the full eligible suite through the same plan.

- `decision::Compared` serves `decide` and `collect --diff`. The caller supplies the listing, so a refresh compiles only the instrumented build. The collection takes over the snapshot, the context, and the suite.
- `selection.rs` keeps the only selection rule. A refresh adds the stored tests that the request excludes to the tests that it judges, so path rules reach them too.
- The report has the new fields `ran`, `retained`, `removed`, `fallback_paths`, `reasons`, and `hidden`, and the causes `missing-baseline` and `hidden-tests`. It stays at version 1. The database format did not change.

The work found two ways to take an existing test for a deleted one:

- Nextest leaves binaries out of a listing under `--platform-filter` without saying so. Ripple now treats the option as a filter, so the complete inventory has every binary.
- A request with other packages or targets than the baseline builds fewer tests. Ripple then lists the whole workspace with the same features, as ADR-TWO-INVENTORIES asks, before it removes a test. This can replace a program that the tests start, so Ripple builds the requested suite again afterwards.

Implements REQ-DIFF-COLLECTION, REQ-REFRESH-OUTCOME, and REQ-EXECUTED-SET, which stay Draft until the maintainer accepts them. Text changed in ADR-COLLECT-REPORT, ADR-REFRESH-POINT, and REQ-DIFF-COLLECTION.

Proof: `cargo nextest run -p cargo-ripple --test diff_collection` passes 15 cases against the built binary, four of them with and without Git. A log that the fixture writes shows which tests ran. Each refusal compares the baseline file byte for byte. Seven deliberate faults in the new code each made at least one case fail. `pnpm run checks` passes.

Ruled out:

- A second copy of the decision in `collect`. It would have to repeat how the baseline and the workspace are compared.
- Widening `Configuration::matches` to the complete inventory for every command. `select` and `run` must stay within the request.
- Treating an absent test as deleted if the request builds fewer packages.

Limits:

- The search of the whole workspace uses `--all-targets`. If a target does not build, for example a benchmark that needs a nightly compiler, the refresh fails and removes nothing.
- A new, renamed, or deleted test file affects its whole package and the packages that depend on it. This is the selection rule of ADR-CHANGE-EFFECTS.

## Follow-up: review findings of PR 31

Two reviews found that a refresh could delete the coverage of a live test. The search of the whole workspace was meant to prove that an absent test is gone, but it does not prove that. This replaces the rule described above.

- Only a compatible baseline can lose a test. Its context equals the current one, so the request builds the same packages, targets, and features. The complete inventory of that request must then lack the test.
- With an incompatible baseline, an absent test counts as hidden. The refresh stops with `hidden-tests` and stores nothing. This also holds for a test that was deleted, until the options and manifests agree again or `collect --full` runs.
- The listing with `--workspace --all-targets` is gone. A target that does not build no longer fails a refresh that does not request it.
- `collect --diff` reports a baseline without read permission as `unreadable-baseline`. `collect --full` still reports `storage-failed`.
- A decision builds the set of judged tests once instead of copying the suite. The plan puts each test into one of four sets in one pass.

The context inputs that establish the scope:

- `packages` holds `--package`, `--exclude`, and `--workspace` as given, or the default members with their versions.
- `options` holds `--lib`, `--bin`, `--test`, `--all-targets`, and the other target options, and every option that Ripple does not read by name.
- `features` holds the three feature options. It now also holds the directory of the current manifest if one of them is given. The old resolver applies the options to that package, even if `--package` names another one. Without it, a refresh from another directory removed a live test although the contexts were equal.
- `manifests` and `lockfile` give these options their meaning. `target`, `toolchain`, `compiler-flags`, `cargo-profile`, and `cargo-configuration` cover the other sources of `cfg`.

Proof: `cargo nextest run -p cargo-ripple --test diff_collection` passes 20 cases against the built binary. These failed at the merged head before the fix:

- `a_package_that_a_new_version_excludes_keeps_its_coverage`
- `a_target_that_cargo_does_not_test_by_default_keeps_its_coverage`
- `a_test_that_a_feature_of_another_package_disables_keeps_its_coverage`
- `a_refresh_refuses_a_baseline_without_read_permission`
- `an_incompatible_baseline_collects_in_full_and_names_the_inputs`, with a deleted test

`a_test_behind_a_feature_of_the_current_package_keeps_its_coverage` fails without the directory in `features`. `pnpm run checks` passes.

Ruled out: a wider listing of the workspace to confirm removals. Package specifications, `test = false`, and feature unification each hide a live test from it.

Limit: a build script can set a `cfg` from an environment variable that the workspace does not declare. The context does not record that variable, so a test behind the `cfg` looks deleted. ADR-CONTEXT-INPUTS asks the user to declare it.

## Follow-up: the current package is always an input

A second check of PR 31 found one more way to delete the coverage of a live test. With resolver 1, Cargo also enables what the package of the current manifest asks of its dependencies, without any feature option. A baseline from the directory of `store` with `--package store` looked compatible with the same request from another package that enables a feature of `store`. The refresh then removed a test that the feature disables.

- The input `packages` now always holds the directory of the manifest that Cargo starts from, found from the working directory or `--manifest-path`. It counts under every resolver, with or without feature options.
- The input `features` holds only the three feature options again. This replaces what the section above says about the directory.
- A request from another package directory now finds the baseline incompatible. `collect --diff` then collects in full, or stops with `hidden-tests` if the build lacks a stored test. `select` and `run` use the full suite.
- A baseline written by an earlier build was incompatible already, because `collector-build` holds the digest of the executable. Its `packages` value also lacks the directory now. No format changed.

The maintainer approved edits to ADR-TWO-INVENTORIES, ADR-CHANGE-EFFECTS, and RISK-STALE-INVENTORY, which now describe the removal rule. ADR-CONTEXT-INPUTS gained one sentence about the directory.

Proof: these tests run the built binary. Both failed at 0839ca3, with exit status 0 and `store::data reads` removed:

- `a_test_that_the_package_of_the_directory_disables_keeps_its_coverage`
- `a_test_that_the_package_of_the_manifest_path_disables_keeps_its_coverage`

`a_request_without_packages_fits_its_own_baseline` covers requests from the root and from a package. `pnpm run checks` passes.

Ruled out: detecting the resolver, or recording the directory only for some requests. A wrong guess would lose tests.
