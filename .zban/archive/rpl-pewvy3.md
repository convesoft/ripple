---
title: Adapt the Increment agent guide to Ripple’s current workflow
status: done
type: task
created_at: 2026-12-25T07:12:36Z
closed_at: 2026-12-25T07:15:26Z
---

Use the Increment AGENTS.md template to document the commands, checks, and hand-in rules available in this checkout. Keep the project guidance consistent with ADR-WORKSPACE, ADR-SHARED-IDENTITIES, REQ-FORMAT-VERSIONS, and REQ-PUBLISH-BASELINE.

- [x] Replace the starter text and example rows with Ripple’s current tools and constraints.
- [x] Check the build, registered commands, report path, and links against the checkout.

## Summary of Changes

Adapted the Increment template to the Rust workspace under ADR-WORKSPACE and ADR-SHARED-IDENTITIES. Kept the format and data safety rules from REQ-FORMAT-VERSIONS and REQ-PUBLISH-BASELINE. Omitted unavailable commands and model assignments. Delegation inherits Increment defaults.

Verified the template headings, registered commands, links, and JUnit path. The Nx build and `pnpm run test`, `pnpm run check`, `pnpm run check:assumptions`, and `pnpm run checks` passed. Six tests ran. Mara validated the project and found no lost tests or verification.
