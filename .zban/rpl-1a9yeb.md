---
title: List the configuration version in capabilities
status: todo
type: task
priority: low
tags:
  - maintainer
discovered_from: rpl-7dn1w8
created_at: 2026-12-25T11:02:12Z
---

`cargo ripple status` is the first command that reads `[workspace.metadata.ripple]`, whose version is `config::CONFIGURATION_VERSION`. `capabilities` does not report that version.

ADR-RESULT-OUTCOME says that `capabilities` lists the versions of the formats this build reads or writes. The table in ADR-BUILD-IDENTIFIER names only `database`, `exit_status` and `reports`. Both are Accepted ([interface](../docs/interface.mara.md)).

Recommendation: add `configuration` to `formats` and to that table. Keep `capabilities` at version 1 if nothing has been released by then.

- [ ] Get the maintainer's decision.
- [ ] Add the field, or record why the configuration is left out.
