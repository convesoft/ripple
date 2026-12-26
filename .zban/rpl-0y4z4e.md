---
title: Keep the evidence of a program that a test did not start again in a refresh
status: todo
type: bug
parent: rpl-9ybw0t
discovered_from: rpl-yn27zm
created_at: 2026-12-25T21:08:11Z
---

`collect --diff` replaces the evidence of each test that it runs again. A test can save the output of a program and read it back in a later run. The second run then no longer starts the program, and the baseline forgets that the test depends on it. An edit to the program selects nothing.

This does not depend on `thread_local!`. `main` at 2ef6222 has the same miss.

The members `checks` and `tool` do not depend on each other. With `-- --retries 1`, the test `retried` of `checks` behaves as follows:

1. Attempt one starts `tool`, writes its output to a file outside the workspace, and fails.
2. Attempt two finds the file, compares it with a value, and passes.

The value comes from `fn n() -> u8 { b'1' }` or from `thread_local! { static KEY: u8 = const { b'1' }; }`. Run `collect --full`, then `collect --diff` with the file still there. Then change what `tool` prints inside its `main` and run `select`.

| Binary | Fixture | Why the refresh runs `retried` | Selected before the refresh | Gaps after it | Selected after it |
| --- | --- | --- | --- | --- | --- |
| `main` 2ef6222 | without a thread local | an edit to the panic message in the test | `retried` | none | nothing |
| `main` 2ef6222 | without a thread local, attempt one aborts | no edit, only the gap `lost-hits` of attempt one | `retried` | none | nothing |
| PR 39 at 108515c | with a thread local | the same edit | `retried` | none | nothing |
| PR 39 at 108515c | with a thread local | no edit, only the gap `unresolved-source` | `retried` | none | nothing |

`retried` fails in a full run with the changed tool, once the saved file is gone. With no edit and no gap, `main` does not run the test again and keeps the evidence.

See [ADR-REFRESH-POINT, ADR-BASELINE-VALUE](../docs/baseline.mara.md) and [REQ-DIFF-COLLECTION](../docs/collection.mara.md).

- [ ] Decide when a refresh may drop earlier evidence. Keeping the union forever would select a test for a program that it no longer uses, until the next full collection.
- [ ] Test the four rows through the built binary.

## Lead's ruling of 2026-12-26

The reproduction needs a test that keeps state in a file outside the workspace between runs, which is an input that Ripple does not see ([RISK-INDIRECT-INPUTS](../docs/selection.mara.md)). The miss is real but does not block the first release. The fix, if any, is to decide when a refresh may drop earlier evidence.
