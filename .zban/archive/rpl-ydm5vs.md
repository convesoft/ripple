---
title: Decide whether to keep coverage of host-loaded libraries as planned work
status: done
type: task
tags:
  - maintainer
created_at: 2026-12-25T10:48:20Z
closed_at: 2026-12-25T10:57:48Z
---

Coverage of a workspace library loaded by a non-Rust host was filed on 2026-12-25 as a feature (rpl-8a2nde) with an investigation (rpl-63hwft). The evidence for it was overstated. The maintainer decides whether either issue stays.

See [ADR-CANDIDATES](../docs/product.mara.md), [REQ-INSTRUMENTATION, REQ-ATTRIBUTION](../docs/collection.mara.md).

## What changed

The first brief from the Mara thread said that coverage of the addon `mara-node` would let the `library_*` tests among Mara's 10 host tests be selected by coverage, against 244 to 279 s of summed test time. A review of Mara's pull request #297 corrected that on the same day.

- `library_parity` also starts Chromium and loads the browser package, which reports no coverage.
- `library_daemon` ends daemons with `SIGKILL`, and a killed process writes no profile. That case belongs to rpl-ybj4e8.
- `library_types` checks TypeScript types and never loads the addon.
- `library_timing` might gain. That is not established. It took 5 s on x64, of 244 s for the binary.

Mara would save about 5 s of test time at most and would pay for an instrumented build of the addon in every collection. The Mara thread recommends cancelling Mara's issue `mara-ryb5rz`. No other workspace has asked for this.

The maintainer agreed on 2026-12-25 to list this as proposal 14 in ADR-CANDIDATES with timing "First follow-up". That answer rested on the overstated brief. It was not applied. ADR-CANDIDATES still lists thirteen proposals.

## Questions

- [x] Does rpl-8a2nde stay as planned work, stay as an unscheduled draft, or get cancelled?
- [x] Does rpl-63hwft follow the same answer?
- [x] If the feature stays, does ADR-CANDIDATES gain a fourteenth row, and may REQ-INSTRUMENTATION and REQ-ATTRIBUTION be amended?

## Recommendation

Cancel both issues and add no row. The only known consumer gains about 5 s, and no evidence shows a workspace whose host tests would be narrowed. Every collection would pay for the extra build. File the feature again when a workspace shows tests that load a library in a non-Rust host, exit normally, and are costly enough to be worth selecting.

The facts about cargo-affected and Ripple in rpl-63hwft were not challenged, so a later attempt can start from them.

## Summary of Changes

The maintainer answered on 2026-12-25 with the corrected evidence in view. The feature is good on its own merit even though Mara gains little. Mara's report changes only the priority. The recommendation to cancel was declined.

- rpl-8a2nde stays as a deferred draft. It is no longer justified by Mara's test time.
- rpl-63hwft stays and returns to `todo` with low priority. It does not run ahead of first-release work.
- ADR-CANDIDATES gained proposal 14, "Cover libraries loaded by other hosts". The agent chose the timing "Investigate later" as its reading of the lower priority. The earlier answer of "First follow-up" rested on the overstated brief. ADR-FIRST-RELEASE now counts fourteen proposals.
- The amendments to REQ-INSTRUMENTATION and REQ-ATTRIBUTION follow the feature and are worded after the investigation. Neither requirement changed here.

Proof: `pnpm run checks` passed, including Mara validation and `zban check`. Ruled out: cancelling both issues, which the maintainer declined, and keeping "First follow-up", which the corrected gain no longer supports.

Mara items touched: ADR-CANDIDATES, ADR-FIRST-RELEASE.
