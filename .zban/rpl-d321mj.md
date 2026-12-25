---
title: Cleanup deletes a directory that replaced the private one
status: todo
type: bug
discovered_from: rpl-hpkbb3
created_at: 2026-12-25T19:35:45Z
---

A collection keeps its profiles in `target/ripple/collect-<random>` and removes that path when it ends. If something moves the directory away during the run and puts another one there, the cleanup deletes the replacement with everything in it. `main` at 441ab7c does this too.

Reproduction: a package with this test.

```rust
#[test]
fn replaces_the_private_directory() {
    use std::fs;
    for entry in fs::read_dir("target/ripple").unwrap().flatten() {
        if entry.file_name().to_string_lossy().starts_with("collect-") {
            fs::rename(entry.path(), "moved").unwrap();
            fs::create_dir(entry.path()).unwrap();
            fs::write(entry.path().join("precious"), "of the caller").unwrap();
        }
    }
}
```

`cargo ripple collect --full` ends. The directory with `precious` is gone, and `moved` still holds the private files of Ripple.

The cause is the drop of the `TempDir` in `collection/runner.rs`, which removes by path. `private_directory` also serves `run`.

- [ ] Remove only the directory that Ripple created, for example by comparing its device and inode with those of an open descriptor.
- [ ] Prove it with a test that replaces the directory during a run.
