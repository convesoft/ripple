---
title: List the configuration version in capabilities
status: done
type: task
priority: low
tags:
  - maintainer
discovered_from: rpl-7dn1w8
created_at: 2026-12-25T11:02:12Z
closed_at: 2026-12-25T13:18:44Z
---

`cargo ripple status` is the first command that reads `[workspace.metadata.ripple]`, whose version is `config::CONFIGURATION_VERSION`. `capabilities` does not report that version.

ADR-RESULT-OUTCOME says that `capabilities` lists the versions of the formats this build reads or writes. The table in ADR-BUILD-IDENTIFIER names only `database`, `exit_status` and `reports`. Both are Accepted ([interface](../docs/interface.mara.md)).

Recommendation: add `configuration` to `formats` and to that table. Keep `capabilities` at version 1 if nothing has been released by then.

- [x] Get the maintainer's decision.
- [x] Add the field, or record why the configuration is left out.

## Summary of Changes

The maintainer approved listing the version on 2026-12-25. `capabilities` reports `formats.configuration` from `config::CONFIGURATION_VERSION`, and the text output names it. The table in ADR-BUILD-IDENTIFIER lists it. The capabilities report stays at version 1, since nothing has been released.

Proof: `NX_DAEMON=false NX_USE_LOCAL=true pnpm run checks` passed with 190 cases. `capabilities_are_one_versioned_result_without_a_baseline` compares the whole report, so it fails without the field.
