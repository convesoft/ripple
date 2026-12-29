---
title: Reuse the instrumented build of another worktree
status: todo
type: task
priority: low
created_at: 2026-12-29T16:12:50Z
---

A new worktree can copy the baseline and select from it at once. It cannot reuse the instrumented build, so its first collection compiles every dependency again. This matters if one machine collects in several worktrees, for example to replay many commits side by side.

`BuildConfig` in `crates/cargo-ripple/src/build/config.rs` names the build directory `target/ripple/build-<hash>`, where the hash covers the serialized `Plan`. The plan holds `workspace_root`, an absolute path. The same workspace at another path therefore gets another directory, and a copy under the old name is never used.

Seen on 2026-12-29 with 243aa98 in Mara's replay playground (branch `playground/ripple-replay`, step 42):

- After `collect --full`, `target/ripple` takes 3.9 GB. `baseline.sqlite` is 3.5 MB of it and works in another worktree.
- With a copy of the ordinary `target/debug`, the first test build in a new worktree took 10 to 11 s and compiled 6 crates, against 49 to 51 s and 195 crates without it. The gain for the instrumented build was not measured.

`install` already replaces the plan and the link to the wrapper if they differ. The links to `runtime` and `built` files hold absolute targets in the old worktree. `links.json` records them, and `reserve` removes the recorded links before a build.

- [ ] Measure the first `collect --diff` in a new worktree of the playground that `AGENTS.md` describes and that has the copied baseline, now and with a copied build directory that Ripple finds. Measure the first `collect --full` the same way if it is cheap to add. The maintainer decides whether to go on or close this, from the joint recommendation of rpl-q9az3t.
- [ ] Name the directory without the path of the workspace. Look at the other absolute paths in the plan too, `external_roots` and `instrumented_externals`. Different plans at one path must still get different directories.
- [ ] Show that Cargo reuses the instrumented dependencies although the wrapper then has another path.
- [ ] Test a copied build directory through the built binary: the collection uses no file of the old worktree, neither a declared `runtime` file nor a program that a test finds through `CARGO_MANIFEST_DIR`, and changes nothing there.
- [ ] Say in the docs how to copy the directory safely while no collection or Cargo build runs in it.

See [REQ-INSTRUMENTATION, ADR-RUNTIME-LINKS](../docs/collection.mara.md) and [REQ-PATH-BASE](../docs/baseline.mara.md).

The investigation rpl-q9az3t does the first task, and its recommendation covers this issue too. The other tasks wait for that.
