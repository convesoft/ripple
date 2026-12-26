---
title: Build again when a symbolic link leads to a file older than the last build
status: todo
type: bug
priority: high
parent: rpl-9ybw0t
discovered_from: rpl-g0jay3
created_at: 2026-12-26T08:59:14Z
---

Cargo builds again only if a source is newer than the last build. If a symbolic link then leads to an older file, Cargo reuses the old binary. `collect --diff` runs that binary, the test passes, and the refresh stores it. The next `select` is empty, although a new build would fail. A `run` can probably reuse the old binary for the same reason. That is not tested.

```sh
# src/lib.rs: mod a; #[test] fn calls_a() { assert_eq!(a::f(), 1); }
# src/a.rs -> one.rs, where f returns 1. In src/two.rs it returns 2.
cargo ripple collect --full
ln -sfn two.rs src/a.rs && git commit -qam relink
cargo ripple select          # calls_a, as it should
cargo ripple collect --diff  # succeeds with the old binary
cargo ripple select          # nothing
touch src/two.rs && cargo test  # calls_a fails
```

Seen through the built binary on the branch of `rpl-g0jay3`. The tests in `linked_sources.rs` and `included_sources.rs` write the new target again before the refresh.

The baseline knows which links lead elsewhere and which packages compile through them. One option is to make Cargo build those packages again in the build directory of Ripple.

- [ ] Decide whether a refresh and a run must build again after a link leads elsewhere.
- [ ] Test the sequence above through the built binary, without writing the target again.
