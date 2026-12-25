---
title: Decide when coverage of host-loaded libraries joins the candidates
status: done
type: task
tags:
  - maintainer
created_at: 2026-12-25T10:48:20Z
closed_at: 2026-12-25T10:53:44Z
---

Coverage of a workspace library loaded by a non-Rust host is not among the thirteen proposals in ADR-CANDIDATES. Adding it changes scope and two Accepted requirements, so the maintainer decides. The maintainer asked on 2026-12-25 for the issues to be filed. This issue holds the questions that the request left open.

See [ADR-CANDIDATES](../docs/product.mara.md), [ADR-FIRST-RELEASE](../docs/index.mara.md), [REQ-INSTRUMENTATION, REQ-ATTRIBUTION](../docs/collection.mara.md).

## Questions

- [x] Does ADR-CANDIDATES gain a fourteenth row for this candidate, and with which timing?
- [x] May REQ-INSTRUMENTATION and REQ-ATTRIBUTION be amended to cover libraries that no Rust target links and hosts that are not Rust? Both are Accepted and speak of tests and executables today.
- [x] May a public report gain the path of each built library, so that a caller can place the file where its tests load it? That adds to a versioned format. Not answered here. The recommendation did not cover it, so rpl-8a2nde asks again once the investigation shows what the caller needs.

## Recommendation

- Add the row with timing "First follow-up". The first release is what Mara and nx-rust need to switch tools, and cargo-affected does not cover this case either. Mara keeps its path rule for the host tests until then.
- Run the investigation before the first release if it is cheap. It writes no production code and tells whether the follow-up is a small build change or a larger one.
- Approve the amendments in principle now. Word them after the investigation reports what Cargo builds and what the profile contains.

Mara's side is `mara-ryb5rz`, a draft that waits for a Ripple release.

## Summary of Changes

The maintainer agreed with the recommendation on 2026-12-25.

- ADR-CANDIDATES gained proposal 14, "Cover libraries loaded by other hosts", with timing "First follow-up". ADR-FIRST-RELEASE now counts fourteen proposals.
- The investigation rpl-63hwft may run before the first release if it is cheap.
- Amending REQ-INSTRUMENTATION and REQ-ATTRIBUTION is approved in principle. rpl-8a2nde words the amendments after the investigation. Neither requirement changed here.
- The report path question stays open in rpl-8a2nde.

Proof: `pnpm run checks` passed, including Mara validation and `zban check`. Ruled out: wording the requirement amendments now, because the investigation has not reported what Cargo builds or what the profile contains.

Mara items touched: ADR-CANDIDATES, ADR-FIRST-RELEASE.
