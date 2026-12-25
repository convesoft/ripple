use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::Command;

use cargo_ripple::items::workspace::{InputChange, SnapshotError, WorkspaceSnapshot};
use cargo_ripple::items::{ItemId, SourcePath};
use tempfile::TempDir;

fn git(directory: &Path, arguments: &[&str]) {
    let output = Command::new("git")
        .arg("-C")
        .arg(directory)
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args(["-c", "protocol.file.allow=always"])
        .args(arguments)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
}

fn write(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// A Cargo workspace with one file for each kind of edit, plus build output and an ignored file
/// that must never count.
fn populate(root: &Path) {
    write(root, "Cargo.toml", "[workspace]\n");
    write(root, ".gitignore", "*.log\n");
    write(root, "debug.log", "1");
    write(
        root,
        "target/CACHEDIR.TAG",
        "Signature: 8a477f597d28d172789f06886806bc55\n",
    );
    write(root, "target/debug/out", "1");
    for name in [
        "staged", "unstaged", "renamed", "deleted", "comment", "same",
    ] {
        write(
            root,
            &format!("src/{name}.rs"),
            &format!("fn {name}() {{ 1 }}\n"),
        );
    }
    write(root, "data/table.txt", "1");
}

/// Apply one edit of each kind, staging them only in a Git checkout.
fn edit(root: &Path, in_git: bool) {
    let stage = |arguments: &[&str]| {
        if in_git {
            git(root, arguments);
        }
    };
    write(root, "src/staged.rs", "fn staged() { 2 }\n");
    stage(&["add", "src/staged.rs"]);
    write(root, "src/unstaged.rs", "fn unstaged() { 2 }\n");
    write(root, "src/untracked.rs", "fn untracked() { 1 }\n");
    fs::rename(root.join("src/renamed.rs"), root.join("src/moved.rs")).unwrap();
    stage(&["add", "-A", "src/renamed.rs", "src/moved.rs"]);
    fs::remove_file(root.join("src/deleted.rs")).unwrap();
    write(root, "src/comment.rs", "// Why.\nfn comment() { 1 }\n");
    write(root, "data/table.txt", "2");
    write(root, "debug.log", "2");
    write(root, "target/debug/out", "2");
}

/// One line per path and one per function, relative to the workspace.
fn describe(changes: &BTreeMap<SourcePath, InputChange>, prefix: &str) -> Vec<String> {
    let mut lines = Vec::new();
    for (path, change) in changes {
        let path = path.as_path().strip_prefix(prefix).unwrap().display();
        let (kind, rust) = match change {
            InputChange::Added(rust) => ("added", rust),
            InputChange::Removed(rust) => ("removed", rust),
            InputChange::Modified(rust) => ("modified", rust),
        };
        lines.push(format!("{kind} {path}"));
        let Some(rust) = rust else { continue };
        for (kind, ids) in [
            ("changed", &rust.changed),
            ("removed", &rust.removed),
            ("added", &rust.added),
        ] {
            for ItemId { qualified_name, .. } in ids {
                lines.push(format!("  {kind} {qualified_name}"));
            }
        }
    }
    lines
}

const EXPECTED: &[&str] = &[
    "modified data/table.txt",
    "modified src/comment.rs",
    "removed src/deleted.rs",
    "  removed deleted",
    "added src/moved.rs",
    "  added renamed",
    "removed src/renamed.rs",
    "  removed renamed",
    "modified src/staged.rs",
    "  changed staged",
    "modified src/unstaged.rs",
    "  changed unstaged",
    "added src/untracked.rs",
    "  added untracked",
];

fn capture(workspace: &Path) -> WorkspaceSnapshot {
    WorkspaceSnapshot::capture(workspace, None).unwrap()
}

// @mara verifies REQ-WORKSPACE-CHANGES
// @mara verifies ADR-OPTIONAL-GIT
#[test]
fn a_nested_checkout_and_a_copy_without_git_report_the_same_edits() {
    let scratch = TempDir::new().unwrap();
    let repository = scratch.path().join("repository");
    let nested = repository.join("rust");
    populate(&nested);
    write(&repository, "shared/schema.json", "{}");
    git(&repository, &["init", "-q"]);
    // Leave the build output untracked without an ignore rule for it.
    git(&repository, &["add", ".", ":!rust/target"]);
    git(&repository, &["commit", "-qm", "base"]);
    let before = capture(&nested);
    assert_eq!(before.root, repository.canonicalize().unwrap());
    assert_eq!(before.workspace, Path::new("rust"));
    let shared = SourcePath::new("shared/schema.json").unwrap();
    assert!(before.inputs.contains_key(&shared));

    let copy = scratch.path().join("copy");
    populate(&copy);
    let copy_before = capture(&copy);
    assert_eq!(copy_before.root, copy.canonicalize().unwrap());

    edit(&nested, true);
    edit(&copy, false);
    let changes = before.changes_to(&capture(&nested)).unwrap();
    assert_eq!(describe(&changes, "rust"), EXPECTED);
    // An intervening commit leaves the same differences.
    git(&repository, &["add", "-A", ".", ":!rust/target"]);
    git(&repository, &["commit", "-qm", "edits"]);
    let changes = before.changes_to(&capture(&nested)).unwrap();
    assert_eq!(describe(&changes, "rust"), EXPECTED);

    let copy_after = capture(&copy);
    let changes = copy_before.changes_to(&copy_after).unwrap();
    assert_eq!(describe(&changes, ""), EXPECTED);
    // The repository and the copy name paths from different directories.
    let error = before.changes_to(&copy_after).unwrap_err();
    assert_eq!((error.before, error.after), ("rust".into(), "".into()));
}

// @mara verifies REQ-PATH-BASE
// @mara verifies ADR-OPTIONAL-GIT
#[test]
fn a_snapshot_applies_to_a_shallow_clone_and_an_unpacked_copy() {
    let scratch = TempDir::new().unwrap();
    let origin = scratch.path().join("origin");
    populate(&origin);
    git(&origin, &["init", "-q"]);
    git(&origin, &["add", ".", ":!target"]);
    // Git keeps tracking a file that its ignore rules match.
    git(&origin, &["add", "-f", "debug.log"]);
    git(&origin, &["commit", "-qm", "base"]);
    let before = capture(&origin);
    write(&origin, "src/same.rs", "fn same() { 2 }\n");
    git(&origin, &["commit", "-qam", "edit"]);

    let clone = scratch.path().join("clone");
    let url = format!("file://{}", origin.display());
    let target = clone.to_str().unwrap();
    git(scratch.path(), &["clone", "-q", "--depth=1", &url, target]);
    let has_base = Command::new("git")
        .arg("-C")
        .arg(&clone)
        .args(["cat-file", "-e", "HEAD~1"])
        .output()
        .unwrap();
    assert!(!has_base.status.success());
    let expected = ["modified src/same.rs", "  changed same"];
    let changes = before.changes_to(&capture(&clone)).unwrap();
    assert_eq!(describe(&changes, ""), expected);

    fs::remove_dir_all(clone.join(".git")).unwrap();
    let after = WorkspaceSnapshot::capture(&clone, Some(&before)).unwrap();
    let changes = before.changes_to(&after).unwrap();
    assert_eq!(describe(&changes, ""), expected);
    write(&clone, "debug.log", "2");
    let after = WorkspaceSnapshot::capture(&clone, Some(&before)).unwrap();
    let changes = before.changes_to(&after).unwrap();
    assert!(describe(&changes, "").contains(&"modified debug.log".into()));
}

// @mara verifies REQ-WORKSPACE-CHANGES
#[test]
fn a_copy_in_an_ignored_directory_uses_its_own_root() {
    let scratch = TempDir::new().unwrap();
    write(scratch.path(), ".gitignore", "/unpacked\n");
    git(scratch.path(), &["init", "-q"]);
    let workspace = scratch.path().join("unpacked");
    populate(&workspace);
    let snapshot = capture(&workspace);
    assert_eq!(snapshot.root, workspace.canonicalize().unwrap());
    assert!(
        snapshot
            .inputs
            .contains_key(&SourcePath::new("src/same.rs").unwrap())
    );
}

// @mara verifies REQ-WORKSPACE-CHANGES
#[test]
fn links_submodules_and_embedded_repositories_supply_their_files() {
    let scratch = TempDir::new().unwrap();
    let library = scratch.path().join("library");
    write(&library, "lib.rs", "fn library() { 1 }\n");
    git(&library, &["init", "-q"]);
    git(&library, &["add", "."]);
    git(&library, &["commit", "-qm", "base"]);

    let root = scratch.path().join("root");
    populate(&root);
    git(&root, &["init", "-q"]);
    git(
        &root,
        &[
            "submodule",
            "add",
            "-q",
            library.to_str().unwrap(),
            "module",
        ],
    );
    write(&root, "embedded/lib.rs", "fn embedded() { 1 }\n");
    git(&root.join("embedded"), &["init", "-q"]);
    write(scratch.path(), "outside.rs", "fn outside() { 1 }\n");
    symlink(
        scratch.path().join("outside.rs"),
        root.join("src/linked.rs"),
    )
    .unwrap();
    symlink("missing", root.join("dangling")).unwrap();

    let before = capture(&root);
    write(&root, "module/lib.rs", "fn library() { 2 }\n");
    write(&root, "embedded/lib.rs", "fn embedded() { 2 }\n");
    write(scratch.path(), "outside.rs", "fn outside() { 2 }\n");
    fs::remove_file(root.join("dangling")).unwrap();
    symlink("elsewhere", root.join("dangling")).unwrap();
    let changes = before.changes_to(&capture(&root)).unwrap();
    assert_eq!(
        describe(&changes, ""),
        [
            "modified dangling",
            "modified embedded/lib.rs",
            "  changed embedded",
            "modified module/lib.rs",
            "  changed library",
            "modified src/linked.rs",
            "  changed outside",
        ]
    );
}

// @mara verifies ADR-OPTIONAL-GIT
#[test]
fn a_broken_checkout_and_a_missing_workspace_are_errors() {
    let scratch = TempDir::new().unwrap();
    let missing = WorkspaceSnapshot::capture(scratch.path(), None);
    assert!(matches!(missing, Err(SnapshotError::Io { .. })));
    populate(scratch.path());
    write(scratch.path(), ".git", "gitdir: nowhere\n");
    let broken = WorkspaceSnapshot::capture(scratch.path(), None);
    assert!(
        matches!(broken, Err(SnapshotError::Git { .. })),
        "{broken:?}"
    );
}
