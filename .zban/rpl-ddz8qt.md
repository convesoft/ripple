---
title: Reuse the instrumented build of another worktree
status: todo
type: task
blocked_by:
  - rpl-699fr0
created_at: 2026-12-29T16:12:50Z
---

A new worktree can copy the baseline and select from it at once. It cannot reuse the instrumented build, so its first collection compiles every dependency again. This matters if one machine collects in several worktrees, for example to replay many commits side by side.

`BuildConfig` in `crates/cargo-ripple/src/build/config.rs` names the build directory `target/ripple/build-<hash>`, where the hash covers the serialized `Plan`. The plan holds `workspace_root`, an absolute path. The same workspace at another path therefore gets another directory, and a copy under the old name is never used.

Seen on 2026-12-29 with 243aa98 in Mara's replay playground (branch `playground/ripple-replay`, step 42):

- After `collect --full`, `target/ripple` takes 3.9 GB. `baseline.sqlite` is 3.5 MB of it and works in another worktree.
- With a copy of the ordinary `target/debug`, the first test build in a new worktree took 10 to 11 s and compiled 6 crates, against 49 to 51 s and 195 crates without it. The gain for the instrumented build was not measured.

`install` already replaces the plan and the link to the wrapper if they differ. The links to `runtime` and `built` files hold absolute targets in the old worktree. `links.json` records them, and `reserve` removes the recorded links before a build.

- [x] Measure the first `collect --diff` in a new worktree of the playground that `AGENTS.md` describes and that has the copied baseline, now and with a copied build directory that Ripple finds. Measure the first `collect --full` the same way if it is cheap to add. The maintainer decides whether to go on or close this, from the joint recommendation of rpl-q9az3t.
- [ ] Name the directory without the path of the workspace. Look at the other absolute paths in the plan too, `external_roots` and `instrumented_externals`. Different plans at one path must still get different directories.
- [ ] Show that Cargo reuses the instrumented dependencies although the wrapper then has another path.
- [ ] Test a copied build directory through the built binary: the collection uses no file of the old worktree, neither a declared `runtime` file nor a program that a test finds through `CARGO_MANIFEST_DIR`, and changes nothing there.
- [ ] Say in the docs how to copy the directory safely while no collection or Cargo build runs in it.

See [REQ-INSTRUMENTATION, ADR-RUNTIME-LINKS](../docs/collection.mara.md) and [REQ-PATH-BASE](../docs/baseline.mara.md).

The maintainer decided on 2026-12-29, after rpl-q9az3t, to raise this to normal priority and to build it after rpl-699fr0. A refresh in each worktree pays off only once ordinary commits select few tests. If rpl-699fr0 is cancelled, ask the maintainer again whether this is worth it.

## Results of 2026-12-29

The maintainer raised this to normal priority, see above. The reuse saves 38 s once for each worktree that refreshes. Until ordinary commits select fewer tests, a refresh in each worktree saves nothing there. rpl-q9az3t has the joint recommendation.

The first `collect --diff` in a new worktree at step 88 of the playground, with the copied baseline. Three alternating rounds with an unpatched release build of 59d2478. All six runs passed and ran the same 777 tests.

| Coverage build | Median | Range | Build | Tests | Crates compiled |
| --- | --- | --- | --- | --- | --- |
| None | 83.3 s | 81.6 to 83.5 s | 49.9 s | 24.2 s | 197 |
| Copied | 45.5 s | 44.8 to 46.6 s | 11.5 s | 24.1 s | 7 |

- Why a copy is not found: `workspace_root` is part of the hashed plan, as described above. No other field of the plan differed between two worktrees here. `external_roots` lies under Cargo's home, and `instrumented_externals` was empty.
- How the reuse was provoked: a small program computed the name that Ripple gives the plan at the new path, and the copy got that name. This needs no change to Ripple and no mount.
- Cargo reused all dependencies although the wrapper had another path. It compiled only the workspace crates.
- Ripple removed the copied links through `links.json` and made new ones to the new worktree.
- One cold run and two with the copy stored the same baseline identity. The other three differ from it and from each other, two of them cold, so the coverage varies between runs anyway.
- The `mara` program of the reused build names no source of the old worktree. It still holds paths to generated files of dependencies there, as a copied ordinary build does. The fourth task still has to test this.
- Disk on btrfs: the copy shares 1.0 of its 4.2 GB after the first refresh, so it saves time more than space.
- `collect --full` took 80.6 s without a coverage build (one run). It was not measured with a copy.

Scripts, logs, and data: `~/Work/local/experiments/2026-12-29-ripple-worktree-baseline`.
