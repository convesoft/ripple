---
title: Use a released Mara to validate the project
status: todo
type: task
priority: low
created_at: 2026-12-24T20:45:37Z
---

Goal: `scripts/check-assumptions.sh` and CI validate the Mara project with a released Mara, installed as a dependency.

Context: the lean template in `.mara/` was created on 2026-12-24 with a build of Mara's `main` (0.4.1-rc.3). The release 0.4.1-rc.2 from npm reports "Undefined relation scan_hash" and others in `.mara/rules/changes.dl`, and 0.4.1-rc.1 reports five errors. So the script takes `$MARA`, then `~/.local/share/mara-main/bin/mara` where it exists, then the `mara` on `PATH`, and the T3 project overrides the Mara MCP server with the same local build.

- [ ] When a Mara release validates this project, add it to `devDependencies` and let the script call it
- [ ] Remove the local-build path from the script and from AGENTS.md, and the MCP override of the T3 project
