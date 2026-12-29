---
title: Investigate how to avoid repeating the tests of earlier edits
status: done
type: task
priority: low
parent: rpl-n4trbd
related:
  - rpl-ddz8qt
created_at: 2026-12-29T16:22:14Z
closed_at: 2026-12-29T20:09:40Z
---

A selection compares with the last collection. On a branch with several edits, each run therefore repeats the tests of the earlier edits, although they passed. `collect --diff` moves the comparison point, but the user must call it and pay for a run with coverage.

Skipping a test only because it passed is not safe. An edit can make it reach code that its old coverage does not name, and a later edit to that code would then miss it. So a test that ran needs new coverage before its result can count.

- [x] Measure the whole flow below on a series of playground steps in a fresh worktree: how many tests repeat, and what `collect --diff` after each step costs against `run`. Report the first `collect --diff`, which has nothing but the copied baseline, apart from the later ones.
- [x] Do the first task of rpl-ddz8qt, the measurement with and without a reusable coverage build. If the build makes the first update slow, recommend a higher priority for rpl-ddz8qt. Leave its other tasks.
- [x] Compare the options: a documented workflow with `collect --diff`, an opt-in refresh after a run, or no change.
- [x] Ask the maintainer before a run writes to the baseline. REQ-READ-ONLY and ADR-EXPLICIT-COLLECTION now rule that out. The maintainer agreed on 2026-12-29 that `run` stays read-only.

See [REQ-READ-ONLY, ADR-REFRESH-POINT](../docs/baseline.mara.md) and [ADR-EXPLICIT-COLLECTION, REQ-DIFF-COLLECTION](../docs/collection.mara.md).

## The flow to aim for

The maintainer set this goal on 2026-12-29. A new worktree copies the baseline of the main checkout. It then updates its own copy cheaply after each edit, so that later runs do not repeat the tests of earlier edits.

Bring the maintainer one recommendation for this issue and rpl-ddz8qt together.

## Results of 2026-12-29

Ripple 59d2478 as a release build, without a patch. Mara's playground from the state before step 88. Times come from exclusive runs without the wait for a slot, and every timed run passed. The first refresh has three runs for each side. All other cells are one run, and equal runs differed by up to 2.4 s.

### Recommendation

1. Leave `run` as it is. It should not write to the baseline, and no question about that is needed now.
2. Document `collect --diff` as a replacement for `run` on a committed edit, not as an extra step after it. It pays after a change that makes the baseline incompatible, such as `Cargo.lock`. It does not pay after each ordinary commit.
3. Keep rpl-ddz8qt at `low`. Raise it to `normal` when rpl-699fr0 has made the selections of ordinary commits small. If the maintainer wants a refresh in each worktree before that, rpl-ddz8qt is the first thing to build.

### Measured

Each series has five edits. "Refresh" is `collect --diff` in place of `run`.

| Series | Tests with `run` alone | Repeats among them | `run` alone | Refresh, cold first build |
| --- | --- | --- | --- | --- |
| Steps 88 to 92 | 3,915 | 0 | 155.9 s | 239.6 s |
| Five edits inside one function each | 1,245 | 474 | 117.1 s | 156.5 s |

- Steps 88 to 92 each select 777 to 789 tests, also right after a refresh. The new edit selects them again, so a refresh saves none. Their later refreshes took 8.7 to 9.5 s longer than `run`.
- For edits 2 to 5 inside a function, `run` alone took 90.1 s and the refresh 87.1 s. That is no measurable difference. The refresh saved about 25 s of tests and spent about 20 s on its own work.
- That work is 4 to 10 s for each refresh, beside the build and the tests. Most of it comes after the last test and grows with the number of tests. The likely cause is reading the coverage (inferred, not profiled).
- The first refresh takes 83.3 s in a new worktree, and 45.5 s with a coverage build that Ripple finds. See rpl-ddz8qt.
- With that build, the totals would be about 202 s and 119 s (calculated).
- `run` and then `collect --diff` for each edit costs both: 248.8 s for the edits inside a function.
- Step 100 changes `Cargo.lock`. Each `run` then takes the full suite of 1,038 tests, in 25.2 s when nothing needs a build. `collect --diff` fell back to a full collection and took 45.8 s with a warm coverage build. The next `run` had 6 tests.
- `Cargo.lock` changes at 14 of the 100 steps: 3, 8, 10, 11, 12, 14, 24, 32, 43, 47, 48, 63, 68, and 100. Steps 77 to 99 change no manifest, lockfile, or nextest configuration.
- Disk: 4.6 MB for a copied baseline alone. A worktree that refreshes holds a coverage build of 4.2 GB, and 7.2 GB after step 100.

The first edit inside a function selected 173 tests, 149 of them as `changed-file`. rpl-x5vw0q tracks that.

### Options

| Option | What it needs to stay safe | Verdict |
| --- | --- | --- |
| Documented `collect --diff` | Nothing new. It needs a commit, runs all affected tests with coverage, and stores nothing if one fails. | Recommended, for the cases above |
| Opt-in refresh after a run | The tests that ran must run again with coverage, since the result of an ordinary run cannot count. It also needs a clean commit that does not change meanwhile, the lock of the baseline, and a change to REQ-READ-ONLY and ADR-EXPLICIT-COLLECTION. | Not now. It costs more than `collect --diff` alone. |
| No change | Nothing | Loses little today, but nothing tells users to refresh after a `Cargo.lock` change |

### Uncertain

- Mara's whole suite needs only about 24 s on this machine. A slower suite gains more from a refresh (inferred).
- The edits inside a function are artificial. They stand for the small selections that the epic aims for.
- `collect --diff` refuses uncommitted edits, so it does not cover the cycle before a commit.

The last task stays open. It applies only if the maintainer wants a run that writes. Scripts, logs, and data: `~/Work/local/experiments/2026-12-29-ripple-worktree-baseline`.

## Summary of Changes

The maintainer agreed to the recommendation on 2026-12-29, with one change: rpl-ddz8qt goes to normal priority now and is built after rpl-699fr0.

- `run` stays read-only. A refresh after a run would repeat the tests with coverage and cost more than `collect --diff` alone.
- ADR-EXPLICIT-COLLECTION says when to use `collect --diff` in place of `run`, and why `run` has no option for it. The README links there.
- Proof: the measurements above. No code changed.
