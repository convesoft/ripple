---
title: Follow links below or into an output directory
status: todo
type: bug
priority: low
parent: rpl-9ybw0t
discovered_from: rpl-g0jay3
created_at: 2026-12-26T09:13:07Z
---

`select` leaves out the test in both cases. The workspace has one package, and `src/one.rs` and `src/two.rs` hold `f` with the results 1 and 2.

**A tracked link below the output directory**

```sh
mkdir -p target && ln -s ../src/one.rs target/a.rs && git add -f target/a.rs
# src/lib.rs: #[path = "../target/a.rs"] mod a; #[test] fn calls_a() { assert_eq!(a::f(), 1); }
cargo ripple collect --full
ln -sfn ../src/two.rs target/a.rs && git commit -qam relink
cargo ripple select  # nothing
```

**A tracked link that leads into the output directory**

```sh
# p/a.rs -> ../target/one.rs, and src/lib.rs: #[path = "../p/a.rs"] mod a;
cargo ripple collect --full
ln -sfn ../target/two.rs p/a.rs && git commit -qam relink
cargo ripple select  # nothing
```

The review of pull request 47 found both. A build leaves out every path below an output directory, since Ripple cannot tell a source there from a generated file. ADR-COLLECTION-INPUTS states the limit.

- [ ] Decide whether a tracked link below or into an output directory counts, or whether the limit stays.
