---
title: Cache the pinned Mara grammar in CI
status: done
type: task
parent: rpl-9ybw0t
created_at: 2026-12-25T10:14:16Z
closed_at: 2026-12-25T10:16:26Z
---

The CI run for ebd619c failed because `mara code add rust` got HTTP 503 from raw.githubusercontent.com. Every run downloads the grammar and its test query again. Six parallel PRs would each take that risk on every push.

- [x] Restore and save `~/.cache/mara`, keyed on the Mara revision and `.mara/config.toml`, as Mara's own CI does.
- [x] Retry `mara code add rust` after 5, 20, and 60 seconds on a cold cache.
- [x] Keep the check that the pins in `.mara` did not change.

## Summary of Changes

`.github/workflows/ci.yml` restores `~/.cache/mara` under a key of the Mara revision and `.mara/config.toml`, retries `mara code add rust` after 5, 20, and 60 seconds, and saves the cache before the checks.

Proof: CI run 51768836077 on bb810bf missed the cache, fetched the grammar, and passed. With the network blocked locally, `mara code add rust` succeeded on a warm cache and failed on an empty one. The review found no defect. No run has met a real 503 since.

Ruled out: one `actions/cache` step, which saves only after a passing job.
