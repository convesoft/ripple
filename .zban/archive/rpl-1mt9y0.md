---
title: Retain usable coverage when one profile is unreadable
status: done
type: feature
parent: rpl-9ybw0t
blocked_by:
  - rpl-whh4z2
created_at: 2026-12-24T21:48:06Z
closed_at: 2026-12-25T10:24:45Z
---

A child that exits under a restrictive umask can leave valid data. A killed child can leave a truncated profile alongside a valid parent profile. The two cases need different outcomes.

See [REQ-PROFILE-RECOVERY, REQ-COLLECTION-RESULTS, RISK-LOST-CHILD](../docs/collection.mara.md).

- [x] Collect from a real child under `umask 0777`. Limit permission changes to the staged profiles Ripple owns.
- [x] Recover usable hits from a mix of valid and corrupt profiles. Distinguish incomplete coverage, no usable coverage, and a missing test result.
- [x] Check that an unreadable profile cannot hide a test failure or make an incomplete test safe to skip.

## Shared contracts

`baseline::TestCoverage::of` turns the attempts of a test into complete, incomplete, or missing coverage ([ADR-BASELINE-VALUE](../docs/baseline.mara.md)). Keep the meaning of each `AttemptCoverage` variant, or change both together.

`Gap::LostHits` covers every incomplete attempt without naming its cause. If status needs the cause, give `AttemptCoverage::Incomplete` a fixed code and add the matching `Gap` values.

## Summary of Changes

One unreadable, empty, or corrupt profile now costs an attempt only the hits in that profile.

- Collection opens each staged profile before LLVM does. It restores owner read access on a regular file with a single name and the owner of the attempt directory. A child under `umask 0777` therefore gives complete coverage.
- If a merge fails, each profile is merged alone. The good ones are kept and the attempt is `Incomplete`.
- An attempt with only empty or corrupt profiles is `Unusable`, which `TestCoverage::of` stores as missing. Before, only empty profiles gave `Incomplete` without hits.
- The meaning of `Unusable` in `TestCoverage::of` is the same, and no `Gap` was added. The issue asked for a cause only if status needs one. The collection output keeps the reason.

Mara: added ADR-PROFILE-CHECKS. REQ-PROFILE-RECOVERY stays Draft because selection does not exist yet, so nothing shows that an eligible test with a gap is selected. REQ-COLLECTION-RESULTS stays Draft because nothing publishes a baseline. Both have tests for the part built here.

Proof: `pnpm run checks`. The new case is `an_unusable_profile_costs_only_its_own_hits` in `tests/coverage_collection.rs`. It uses real children, truncated profiles, links to private files, a failing test, and a test without a result.

Ruled out:

- `llvm-profdata merge --failure-mode=all`. LLVM 23.1 crashes on a file it cannot open, whichever other profiles are valid, and lost hits would show only in warning text.
- Checking every profile alone up front. It costs one process per profile in ordinary attempts.

Known limit: LLVM accepts some damaged counters as valid, so not every corrupt profile is detectable.

## Review follow-up

Review found two ways the permission change could reach a file outside staging. Tests reproduced both on 3dc4c2b before the fix.

- A profile replaced by a link between the check and the change. The check and the change now use one `O_PATH` descriptor. Test: `a_profile_replaced_during_the_check_leaves_the_new_target_alone`.
- An attempt directory replaced by a link. Ripple now opens it without following links and reaches the profiles through that descriptor. Such an attempt is `Unusable`. The runner writes its record beside the directory, so the test keeps its result.
- Files that Ripple writes for LLVM moved out of the attempt directory. A link planted there could make Ripple overwrite a file of the user.
- The hard-link test no longer depends on the privileges of the process.

## Second review follow-up

Each case has a test in `tests/coverage_collection.rs` that failed on 4136525.

- An attempt directory renamed to end in `.json` stopped collection, as did a file, link, or pipe with such a name. Collection now ignores entries that are not runner records. Test: `an_entry_that_is_no_record_neither_stops_collection_nor_hides_lost_hits`.
- Ignoring the entry alone made that attempt `Recorded` without the child's hits, because LLVM's runtime creates the directory again. The record now holds the inode of the directory. A replaced directory makes the attempt `Incomplete`.
- A profile completed between the failed merge and the individual checks lost every hit. Collection now merges the files that the checks converted, and the attempt is `Incomplete`. The process was still running after the test, and nothing shows that it had finished writing. Test: `a_profile_completed_after_the_failed_merge_keeps_every_usable_hit`.
- A profile name that starts with `#` was skipped, and the attempt was `Recorded`. Leading spaces, a newline, a comma, or invalid UTF-8 made it `Incomplete`. LLVM now sees only links with names that Ripple chose. A file named exactly `.profraw` was also skipped without notice. Test: `the_name_of_a_profile_cannot_hide_its_hits`.

Ruled out: naming profiles on the command line, which has a length limit.

## Third review follow-up

Earlier fixes worked in place in a directory that the test's processes can still write to. Collection now copies every profile into a new private directory after the run and reads only the copies. This replaces the links to profiles, the size check before the merge, and the detection of a profile that changed between merges.

Each finding has a test in `tests/coverage_collection.rs` that failed on 8f9705b merged with `main`.

- Another directory in the place of an attempt's had the permissions of its private file changed. Ripple now compares the inode first and changes nothing there. Test: `a_directory_in_the_place_of_an_attempts_keeps_its_permissions`.
- Corrupt profiles emptied after the failed merge gave `Incomplete` without hits. The attempt is now `Unusable`. Test: `corrupt_profiles_emptied_after_the_failed_merge_stay_unusable`.
- A child's profile replaced by a link or emptied just before the merge gave `Recorded` without its hits. Test: `a_change_before_the_merge_cannot_hide_the_hits_of_a_child`.

One result of the second follow-up changed. Hits that a process completes after the copy are lost, so that attempt keeps only its other hits and stays `Incomplete`. The test is now `a_profile_completed_after_the_failed_merge_leaves_the_attempt_incomplete`.

Cost on nine fixture tests (ten attempts): no measurable difference. The median collection took 58.9, 59.3, and 58.3 ms before, and 59.2, 58.5, and 58.4 ms after. Each collection copied 36 profiles, 57,392 bytes in total. Large suites were not measured.
