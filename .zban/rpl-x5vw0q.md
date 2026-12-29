---
title: Leave out tests whose closure in a constant did not change
status: todo
type: bug
parent: rpl-n4trbd
blocked_by:
  - rpl-f17z88
  - rpl-f2xs4w
  - rpl-d90dkr
  - rpl-1b88wc
  - rpl-zwftwa
  - rpl-5pmrm6
related:
  - rpl-699fr0
discovered_from: rpl-4j4zz0
created_at: 2026-12-25T17:36:46Z
---

If a file holds a closure in a constant, its hits name no function. An edit to any function of that file then selects every test that ran the closure, with the reason `changed-file`, although nothing outside the function differs. The selection is safe but too wide.

In Mara, one function of `crates/mara/src/cli/read.rs` changed. 16 tests ran it, and exactly those failed once it panicked. Another 52 were selected as `changed-file`.

```rust
pub struct Operation { pub run: fn(u8) -> u8 }
pub const DOUBLE: Operation = Operation { run: |x| x * 2 };
pub fn unrelated() -> u8 { 1 }
// One test calls `DOUBLE.run`, another calls `unrelated`.
```

After a collection, an edit to the body of `unrelated` selects both tests.

[ADR-CHANGE-EFFECTS](../docs/selection.mara.md) says that a file with hits outside every function counts as differing, so this follows the decision. A change outside every function already has the effect `packages`.

- [ ] Decide whether hits outside every function should count only if something outside the functions differs.
- [ ] If so, keep the tests of a closure in a constant selected when the constant changes or when a line shift can alter it.

The maintainer put this into the epic rpl-n4trbd on 2026-12-29. It changes how selection works, so do it after the pull requests 58 to 62 have landed. If the prototype rpl-f17z88 shows that comparing compiled code would solve it too, fold it into rpl-699fr0 instead: move the example and the tasks there and cancel this. If the maintainer then does not approve rpl-699fr0, ask whether to do this on its own.
