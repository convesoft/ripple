---
title: Make local builds and new worktrees faster
status: done
type: task
created_at: 2026-12-29T17:46:14Z
closed_at: 2026-12-29T17:49:15Z
---

Ripple's rebuilds use more CPU, time and disk than they need, and a new worktree compiles every dependency again. The maintainer asked for the settings that helped Mara.

Measured on 2026-12-29 at b90f084 on a machine with 32 threads: `cargo test --workspace --no-run` after an edit of a library file, median of 4 alternating rounds, with the CPU time of the whole job.

| Setting | Time | CPU | Size of a fresh `target/` |
| --- | --- | --- | --- |
| Before | 2.7 s | 31 s | 3.3 GB |
| 4 linker threads | 2.9 s | 19 s | 3.3 GB |
| Line tables only | 1.9 s | 18 s | 1.6 GB |
| Both | 1.7 s | 11 s | 1.6 GB |

A new worktree took 12.6 s for its first test build, and 7.3 to 7.7 s with a copy of `target/debug`.

- [x] Limit LLD to 4 threads on Linux.
- [x] Keep only line tables in debug builds.
- [x] Let `dev setup` copy the debug build of the main checkout. The copy must never make Cargo run code of the main checkout.

## Summary of Changes

- `.cargo/config.toml` limits LLD to 4 threads on Linux, and `Cargo.toml` keeps only line tables in debug builds.
- `dev setup` runs `scripts/copy-builds.sh`, which copies `target/debug` of the main checkout under the lock of Cargo and then renews the times of the sources. Without that, a build of other code in the main checkout counted as current in the worktree: a marker compiled only in the main checkout was in the program of the worktree. With it, the marker was gone after the next build.
- It copies nothing without a debug build in the main checkout, while Cargo builds there, in the main checkout itself, if the worktree already has a build, if the build of the main checkout is or contains a symbolic link (builds in the worktree would write through it), or without Git. A failed copy leaves nothing behind, also after a read-only folder. Each case was run by hand in disposable clones. No automated test covers the script.
- Not copied: the instrumented build of the coverage baseline, whose folder name depends on the path of the workspace.

`dev checks` passed on this change: 378 Rust tests and 29 Node tests.
