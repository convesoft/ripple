---
title: Cache the pinned Mara grammar in CI
status: in-progress
type: task
parent: rpl-9ybw0t
created_at: 2026-12-25T10:14:16Z
---

The CI run for ebd619c failed because `mara code add rust` got HTTP 503 from raw.githubusercontent.com. Every run downloads the grammar and its test query again. Six parallel PRs would each take that risk on every push.

- [x] Restore and save `~/.cache/mara`, keyed on the Mara revision and `.mara/config.toml`, as Mara's own CI does.
- [x] Retry `mara code add rust` after 5, 20, and 60 seconds on a cold cache.
- [x] Keep the check that the pins in `.mara` did not change.
