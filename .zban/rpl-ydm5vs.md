---
title: Decide whether to keep coverage of host-loaded libraries as planned work
status: todo
type: task
tags:
  - maintainer
created_at: 2026-12-25T10:48:20Z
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

- [ ] Does rpl-8a2nde stay as planned work, stay as an unscheduled draft, or get cancelled?
- [ ] Does rpl-63hwft follow the same answer?
- [ ] If the feature stays, does ADR-CANDIDATES gain a fourteenth row, and may REQ-INSTRUMENTATION and REQ-ATTRIBUTION be amended?

## Recommendation

Cancel both issues and add no row. The only known consumer gains about 5 s, and no evidence shows a workspace whose host tests would be narrowed. Every collection would pay for the extra build. File the feature again when a workspace shows tests that load a library in a non-Rust host, exit normally, and are costly enough to be worth selecting.

The facts about cargo-affected and Ripple in rpl-63hwft were not challenged, so a later attempt can start from them.
