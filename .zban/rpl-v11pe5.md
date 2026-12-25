---
title: Identify the tests eligible for a nextest run
status: todo
type: feature
parent: rpl-9ybw0t
created_at: 2026-12-24T21:48:06Z
---

Collection, selection, and execution need the same inventory. Two test binaries may contain tests with identical names. An explicit filter must respect the requested profile.

See [ADR-NEXTEST, ADR-EXACT-EXECUTION, REQ-COLLECTION-RESULTS](../docs/collection.mara.md), [REQ-TEST-SCOPE](../docs/selection.mara.md).

- [ ] Read the nextest JSON inventory. Preserve the package, binary ID, and test name.
- [ ] Compare the eligible set with real nextest runs across packages, targets, ignored tests, profiles, and combined filtersets.
- [ ] Distinguish a test excluded by a filter from one removed from the workspace. Report incomplete discovery.

- [ ] Give two binaries a case named `read` and exclude a third binary in a named profile. Check profile and explicit exclusions against nextest. Combine the user's eligible set with a plan for just one `read` case.

- [ ] Reproduce [RISK-STALE-INVENTORY](../docs/background.mara.md). List a binary under a filter that skips all its cases. Confirm that complete discovery still finds the cases. A discovery error must never become an empty suite.
