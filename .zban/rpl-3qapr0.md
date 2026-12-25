---
title: Collect a full nextest baseline on request
status: todo
type: feature
parent: rpl-9ybw0t
blocked_by:
  - rpl-1mt9y0
  - rpl-7dn1w8
created_at: 2026-12-24T21:48:51Z
---

A developer needs a first baseline before any selection. Collect from the actual build inputs. Leave any cargo-affected database alone.

See [ADR-EXPLICIT-COLLECTION, REQ-FULL-COLLECTION, REQ-COLLECTION-RESULTS](../docs/collection.mara.md), [REQ-PUBLISH-BASELINE, REQ-REFRESH-OUTCOME](../docs/baseline.mara.md).

- [ ] Run `cargo ripple collect --full` in a disposable clean checkout and a workspace without Git. Verify the eligible suite and inspect the resulting snapshot.
- [ ] Record individual gaps alongside usable coverage. Refuse to replace an existing baseline if a nonempty collection yields no usable coverage.
- [ ] Exercise a dirty checkout, build failure, failed test, missing result, and interrupted collection. Compare the previous bytes and check the status, reason, and recovery action.

## Shared contracts

Build a `baseline::Baseline` from the workspace snapshot and `TestCoverage::of`. Publish it against the identity read before the build ([ADR-EVIDENCE-IDENTITY](../docs/baseline.mara.md)).

Return a `report::Report` and list `collect` and the `child-coverage` feature in `capabilities` ([ADR-RESULT-OUTCOME, ADR-BUILD-IDENTIFIER](../docs/interface.mara.md)).
