---
title: Select nextest cases by changed path and filterset
status: todo
type: feature
parent: rpl-9ybw0t
blocked_by:
  - rpl-v11pe5
  - rpl-nwdd6v
created_at: 2026-12-24T21:48:51Z
---

Mara needs to select host tests for changes to browser and Node inputs. It also names tests that stop a subprocess before the child can write a profile.

See [REQ-INPUT-RULES, REQ-TEST-SCOPE, RISK-INDIRECT-INPUTS](../docs/selection.mara.md), [REQ-FORMAT-VERSIONS](../docs/interface.mara.md).

- [ ] Match path globs against changed paths at the reported root. Verify whole binaries and named tests with a real nextest inventory.
- [ ] Combine rule matches without duplicates. Verify that a rule adds a test with no hits and cannot override the requested suite.
- [ ] Test both sides of a rename in a nested workspace. Report invalid rules with the field and the correction.

## Shared contracts

Read the rules from `[workspace.metadata.ripple]` as [ADR-CARGO-METADATA](../docs/interface.mara.md) describes. Own the configuration format version.
