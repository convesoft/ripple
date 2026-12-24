---
title: Give the repository a remote, CI and pull request rules
status: todo
type: task
tags:
  - maintainer
created_at: 2026-12-24T20:45:41Z
---

Goal: the repository is on GitHub as convesoft/ripple, with required checks, and AGENTS.md states how a change is reviewed and merged.

Context: the repository was created locally on 2026-12-24 with no remote. `Cargo.toml` and the placeholder crate `cargo-ripple` 0.0.0 on crates.io already name https://github.com/convesoft/ripple. Creating the repository and choosing its visibility are the maintainer's.

- [ ] Create convesoft/ripple and push `main`
- [ ] A CI workflow runs `pnpm run checks` on pull requests; it needs a Mara that validates the project (see the issue on a released Mara)
- [ ] AGENTS.md has the rules for pull requests, review and merging, as convesoft/mara has
- [ ] A release workflow publishes to crates.io by trusted publishing, and the placeholder 0.0.0 is yanked after the first release
