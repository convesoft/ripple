---
title: Make Mara's replay branch the playground for all Ripple work
status: todo
type: task
priority: high
parent: rpl-n4trbd
created_at: 2026-12-29T16:42:15Z
---

The maintainer decided on 2026-12-29 that the branch `playground/ripple-replay` of Mara is the playground for all development of Ripple, not only for this epic. Today each worker that measures on Mara makes its own copy with settings of its own, and `AGENTS.md` names no place for it.

- [ ] Add the section below to `AGENTS.md` before `## Work & intent tracking`. If the file then exceeds its limit of 120 lines, shorten something else.
- [ ] Point open issues that ask for a measurement on a copy of Mara to the playground, unless they need what it leaves out. rpl-4j4zz0 needs Mara's nightly and pull request flow, so it keeps its copies.

The collection and selection ran on 2026-12-29 with a debug build of 243aa98. The collection at step 90 passed 1,012 tests, and `dev select` chose 782. The central clone exists on the maintainer's machine since then.

## The section

````markdown
### Try a change on Mara

Use the branch [`playground/ripple-replay`](https://github.com/convesoft/mara/tree/playground/ripple-replay) of Mara for every measurement or trial on a real workspace. It replays 428 commits of Mara with fixed build settings, and 100 of them are numbered steps that change production code. Its [README](https://github.com/convesoft/mara/blob/playground/ripple-replay/playground/README.md) lists the commands.

```sh
dev build && export PATH="$PWD/target/debug:$PATH"
git -C ~/Work/github.com/convesoft/mara-playground worktree add --detach "$DIR"   # an absolute path
cd "$DIR" && dev setup
dev step 90 before && dev baseline   # collect with the build under test
dev step 90 && dev select            # then `dev test` shows what fails
```

- For a change to collection, the baseline, or selection, compare the build of `origin/main` with yours on steps that exercise it. Record the steps, both commits of Ripple, the selected tests, and the times in the issue. Collect a baseline with each build, because Ripple refuses the baseline of another build.
- The commits of the steps mostly pass their tests. To look for tests that a selection leaves out, break code on purpose or extend `reference_selection`.
- One central clone per machine provides the builds. If it is missing, create it once: `git clone --branch playground/ripple-replay git@github.com:convesoft/mara.git ~/Work/github.com/convesoft/mara-playground`, then run `dev setup` and `dev test` there. `dev setup` in a worktree copies its builds. Run it right after you add the worktree.
- Do not work in the central clone. Give each agent a worktree, and remove yours when done.
- Never merge the branch or commit to it. If the playground lacks something, file an issue.
- It leaves out `mara::hosts`, `mara::performance`, and Mara's own CI profiles and Nx tasks. Use a disposable copy of Mara for work on those.
````
