---
title: Document how Ripple should avoid repeated changes and overridden selections
status: done
type: task
related:
  - rpl-9zth04
  - rpl-v11pe5
  - rpl-whh4z2
  - rpl-nwp9nj
created_at: 2026-12-25T07:17:27Z
closed_at: 2026-12-25T07:21:54Z
---

Record the failures reported from Mara and propose how Ripple should prevent them. Keep the observations distinct from the draft decisions. See ADR-NEXTEST, REQ-DIFF-COLLECTION, REQ-REFRESH-OUTCOME, REQ-TEST-SCOPE, REQ-COLLECTION-RESULTS, and REQ-RUN-PLAN.

- [x] Check the original reports against the pinned source and the nx-rust reproductions. Preserve the difference between a successful refresh with nothing to update and a new loss of coverage.
- [x] Record the evidence in the background and propose how to advance the whole baseline and preserve the effective test selection.
- [x] Attach the regression cases to the existing implementation issues and verify the Mara links.

## Summary of Changes

Recorded RISK-REPEATED-CHANGES and RISK-PROFILE-OVERRIDE in the [background](../../docs/background.mara.md). Added [ADR-REFRESH-POINT](../../docs/baseline.mara.md) and [ADR-EXACT-EXECUTION](../../docs/collection.mara.md). The first preserves the origin of each test's coverage without comparing every new change to those old revisions. The second keeps the profile and user exclusions effective.

Updated REQ-DIFF-COLLECTION, REQ-WORKSPACE-CHANGES, REQ-REFRESH-OUTCOME, REQ-BASELINE-IDENTITY, REQ-STATUS, and REQ-TEST-SCOPE. Added REQ-EXECUTED-SET. Six implementation and release issues now include regression checks. Requirements remain in Draft until the product checks exist.

Compared the pinned collector source with mara-848c1a, mara-5h6379, nxr-nnsh7d, and nxr-t5cdax. In a disposable project with nextest 0.9.152, a profile override and two separate filtersets each ran three cases. One filterset that combined the binary ID and test name ran the intended case alone. JUnit confirmed the identities. The Mara collection measurements came from the reports.

Mara schema and project validation, `pnpm run check:assumptions`, and `pnpm run checks` passed. Both revision comparisons completed without losses. The six existing Ripple tests cover shared types and the placeholder command.
