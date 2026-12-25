---
title: Distinguish filtered tests from deleted binaries in Ripple’s design
status: done
type: task
related:
  - rpl-v11pe5
  - rpl-ebp9en
  - rpl-9zth04
discovered_from: rpl-ncc71b
created_at: 2026-12-25T07:22:54Z
closed_at: 2026-12-25T07:23:57Z
---

Record the nx-rust follow-up in the background. Make the handling of filtered, renamed, and deleted binaries explicit under ADR-EXACT-EXECUTION, REQ-TEST-SCOPE, and REQ-DIFF-COLLECTION.

- [x] Check the reported filter behavior and the stale binary diagnostic against nextest.
- [x] Document why selection needs the current inventory, and add cases to the implementation issues.

## Summary of Changes

Recorded RISK-STALE-INVENTORY in the [background](../../docs/background.mara.md) with the workaround and reproductions from nxr-t5cdax and nxr-3ws27v. Linked REQ-TEST-SCOPE and REQ-DIFF-COLLECTION and added regression cases to rpl-v11pe5, rpl-ebp9en, and rpl-9zth04.

In a disposable project, `cargo nextest list --message-format json` under a binary filter returned a skipped suite with no cases. Treating that as a deletion would lose live coverage. After a rename, `cargo nextest run` with the old ID failed with status 94. Using only current IDs ran the two intended tests. This verifies nextest behavior. Ripple's implementation checks remain open.

`pnpm run checks`, `pnpm run check:assumptions`, Mara schema and project validation passed. Both revision comparisons completed without losses.
