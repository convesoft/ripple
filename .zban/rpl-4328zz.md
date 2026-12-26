---
title: Run the checks on ARM64 in CI before the first release
status: todo
type: task
priority: low
tags:
  - deferred
parent: rpl-9ybw0t
discovered_from: rpl-4j4zz0
created_at: 2026-12-26T12:59:57Z
---

CI has one x86-64 job. [REQ-PLATFORMS](../docs/interface.mara.md) promises both Linux architectures and stays Draft until ARM64 runs.

Maintainer, 2026-12-26: add this right before the release. The repository is public, so GitHub's ARM64 runners cost nothing.

- [ ] Add an ARM64 job to `.github/workflows/ci.yml` that runs `pnpm run checks`. The workflow is a sensitive path and needs its own review.
- [ ] Accept REQ-PLATFORMS once the job passes.
