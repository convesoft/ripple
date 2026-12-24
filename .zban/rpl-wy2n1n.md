---
title: Limit coverage instrumentation to crates that can compile local code
status: todo
type: feature
parent: rpl-9ybw0t
created_at: 2026-12-24T21:48:06Z
---

Instrumenting every dependency made Mara's full collection expensive. A blanket exclusion can also lose local code that reaches a different crate through generics or macros.

See [ADR-INDEPENDENT-IMPLEMENTATION](../docs/decisions.mara.md), [REQ-INSTRUMENTATION](../docs/collection.mara.md).

- [ ] Build a disposable workspace with a path dependency, vendored code, and external dependencies. Check which crates receive coverage flags, including transitive dependents.
- [ ] Exercise an existing compiler wrapper. Keep the instrumented build separate from ordinary builds.
- [ ] Verify that the source index retains local inputs and omits generated files in build output directories.
