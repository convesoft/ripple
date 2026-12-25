---
title: Retain usable coverage when one profile is unreadable
status: todo
type: feature
parent: rpl-9ybw0t
blocked_by:
  - rpl-whh4z2
created_at: 2026-12-24T21:48:06Z
---

A child that exits under a restrictive umask can leave valid data. A killed child can leave a truncated profile alongside a valid parent profile. The two cases need different outcomes.

See [REQ-PROFILE-RECOVERY, REQ-COLLECTION-RESULTS, RISK-LOST-CHILD](../docs/collection.mara.md).

- [ ] Collect from a real child under `umask 0777`. Limit permission changes to the staged profiles Ripple owns.
- [ ] Recover usable hits from a mix of valid and corrupt profiles. Distinguish incomplete coverage, no usable coverage, and a missing test result.
- [ ] Check that an unreadable profile cannot hide a test failure or make an incomplete test safe to skip.

## Shared contracts

`baseline::TestCoverage::of` turns the attempts of a test into complete, incomplete, or missing coverage ([ADR-BASELINE-VALUE](../docs/baseline.mara.md)). Keep the meaning of each `AttemptCoverage` variant, or change both together.

`Gap::LostHits` covers every incomplete attempt without naming its cause. If status needs the cause, give `AttemptCoverage::Incomplete` a fixed code and add the matching `Gap` values.
