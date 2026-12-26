---
title: Build again when a symbolic link leads to a file older than the last build
status: done
type: bug
priority: high
parent: rpl-9ybw0t
discovered_from: rpl-g0jay3
created_at: 2026-12-26T08:59:14Z
closed_at: 2026-12-26T09:15:15Z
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

- [x] Decide whether a refresh and a run must build again after a link leads elsewhere.
- [x] Test the sequence above through the built binary, without writing the target again.

## Summary of Changes

`collect --full` and `collect --diff` no longer use a binary from before a link changed. Before each build in Ripple's private directory, they delete the outputs of the affected compilations, and Cargo compiles those again with their dependents. Two things trigger this:

- A compilation read a file through a link whose change time is not older than the start of the compiler. This needs no record, and it also covers an interrupted build and a collection without a baseline.
- A link leads elsewhere than in the previous baseline. This covers a renamed directory that holds links. All compilations of the packages that used the link are deleted. If the collection fails, the next one builds them again too.

This holds for links to data as well, since Cargo reuses the binary there in the same way. The ordinary target directory stays untouched.

Proof: `cargo nextest run -p cargo-ripple --test linked_sources` passes. `a_collection_builds_again_after_a_link_leads_to_an_older_file` runs the sequence above. `calls_a` fails, the exit status is 3, and the baseline keeps every byte. `a_collection_builds_again_after_a_directory_of_links_is_replaced` covers the second trigger. Both fail at 3860d20. The tests in `linked_sources.rs` and `included_sources.rs` no longer write the new target again. `pnpm run checks` passes.

What remains:

- `run` selects the right tests, but it uses the ordinary target directory and behaves like plain `cargo nextest run`. If the new target is older than the last build, it can pass with the old binary. Writing the target again helps.
- Without a previous baseline, a collection does not notice a renamed directory of links, or a link replaced by an older regular file.

Ruled out:

- `cargo clean -p`. It needs the profile and target of the request, and deletes more than the affected compilations.
- A file with the targets of the last build. An interrupted build would leave it wrong.

Mara items: ADR-COLLECTION-INPUTS, ADR-CHANGE-EFFECTS, REQ-PUBLISH-BASELINE.
