---
title: Measure and reduce the cost of copying large profiles
status: todo
type: task
priority: deferred
discovered_from: rpl-1mt9y0
created_at: 2026-12-25T11:02:37Z
---

Collection copies every raw profile of an attempt before LLVM reads it ([ADR-PROFILE-CHECKS](../docs/collection.mara.md)). The copy was measured only on a fixture suite: 57 KB in 36 profiles, with no measurable slowdown. The maintainer reports raw profiles of a few GB in some Mara runs, and accepted the copy on 2026-12-25 with improvement deferred.

- [ ] Measure collection time and peak disk use on a suite with profiles of that size, before and after the copy. Try the playground that `AGENTS.md` describes first. It leaves out `mara::hosts` and `mara::performance`, so use a disposable copy of Mara if its profiles stay small.
- [ ] If the cost matters, try a copy-on-write clone (`FICLONE`) with the plain copy as fallback. It keeps the property that every check and every use see the same bytes.
- [ ] Record the result in ADR-PROFILE-CHECKS.
