use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::Command;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use cargo_ripple::config::Workspace;
use cargo_ripple::items::changes::{PositionEvidence, SourceChanges, Uncertainty};
use cargo_ripple::items::workspace::{InputChange, SnapshotError, WorkspaceSnapshot};
use cargo_ripple::items::{ItemId, SourcePath};
use cargo_ripple::nextest::Nextest;
use tempfile::TempDir;

mod common;
use common::{git, write};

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
            format!("src/{name}.rs"),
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
    WorkspaceSnapshot::capture(workspace, None, None, &[]).unwrap()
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
    let after = WorkspaceSnapshot::capture(&clone, Some(&before), None, &[]).unwrap();
    let changes = before.changes_to(&after).unwrap();
    assert_eq!(describe(&changes, ""), expected);
    write(&clone, "debug.log", "2");
    let after = WorkspaceSnapshot::capture(&clone, Some(&before), None, &[]).unwrap();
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

// @mara verifies REQ-WORKSPACE-CHANGES
#[test]
fn a_nested_repository_supplies_the_ignored_files_that_it_tracks() {
    let scratch = TempDir::new().unwrap();
    let repository = |name: &str| {
        let directory = scratch.path().join(name);
        write(&directory, ".gitignore", "*.rs\n");
        write(&directory, "tracked.rs", "fn tracked() { 1 }\n");
        git(&directory, &["init", "-q"]);
        git(&directory, &["add", "-f", "."]);
        git(&directory, &["commit", "-qm", "base"]);
        directory
    };
    let add = |parent: &Path, child: &Path, name: &str| {
        let child = child.to_str().unwrap();
        git(parent, &["submodule", "add", "-q", child, name]);
        git(parent, &["commit", "-qm", "submodule"]);
    };
    let (inner, middle) = (repository("inner"), repository("middle"));
    add(&middle, &inner, "inner");
    let root = scratch.path().join("root");
    populate(&root);
    git(&root, &["init", "-q"]);
    add(&root, &middle, "middle");
    git(
        &root,
        &["submodule", "update", "-q", "--init", "--recursive"],
    );
    fs::rename(repository("embedded"), root.join("embedded")).unwrap();
    write(&root, "middle/ignored.rs", "fn ignored() { 1 }\n");

    let before = capture(&root);
    let ignored = SourcePath::new("middle/ignored.rs").unwrap();
    assert!(!before.inputs.contains_key(&ignored));
    for directory in ["embedded", "middle", "middle/inner"] {
        write(
            &root,
            format!("{directory}/tracked.rs"),
            "fn tracked() { 2 }\n",
        );
    }
    let changes = before.changes_to(&capture(&root)).unwrap();
    assert_eq!(
        describe(&changes, ""),
        [
            "modified embedded/tracked.rs",
            "  changed tracked",
            "modified middle/inner/tracked.rs",
            "  changed tracked",
            "modified middle/tracked.rs",
            "  changed tracked",
        ]
    );
}

// @mara verifies REQ-WORKSPACE-CHANGES
#[test]
fn a_submodule_path_that_leads_back_to_its_parent_ends() {
    let scratch = TempDir::new().unwrap();
    let root = scratch.path().join("root");
    populate(&root);
    git(&root, &["init", "-q"]);
    git(&root, &["add", ".", ":!target"]);
    git(&root, &["commit", "-qm", "base"]);
    let commit = "0123456789012345678901234567890123456789";
    let entry = format!("160000,{commit},loop/root");
    git(&root, &["update-index", "--add", "--cacheinfo", &entry]);
    symlink("..", root.join("loop")).unwrap();
    // An empty `.git` makes Git report the enclosing repository.
    let entry = format!("160000,{commit},hollow");
    git(&root, &["update-index", "--add", "--cacheinfo", &entry]);
    fs::create_dir_all(root.join("hollow/.git")).unwrap();
    write(&root, "hollow/lib.rs", "fn hollow() {}\n");

    let snapshot = capture(&root);
    for path in ["src/same.rs", "hollow/lib.rs"] {
        assert!(
            snapshot
                .inputs
                .contains_key(&SourcePath::new(path).unwrap()),
            "{path}"
        );
    }
}

fn mkfifo(path: &Path) {
    let made = Command::new("mkfifo").arg(path).status().unwrap();
    assert!(made.success());
}

/// Capture on another thread. If it blocks, open each pipe for writing so that it can end.
fn capture_in_time(root: &Path, pipes: &[&Path]) -> WorkspaceSnapshot {
    let (send, receive) = mpsc::channel();
    let workspace = root.to_path_buf();
    let worker = thread::spawn(move || send.send(capture(&workspace)));
    let snapshot = receive.recv_timeout(Duration::from_secs(10));
    if snapshot.is_err() {
        // Opening for both directions never waits.
        let writers: Vec<_> = pipes
            .iter()
            .map(|pipe| fs::File::options().read(true).write(true).open(pipe))
            .collect();
        let _ = receive.recv_timeout(Duration::from_secs(10));
        drop(writers);
        panic!("the capture must not wait for a writer to {pipes:?}");
    }
    worker.join().unwrap().unwrap();
    snapshot.unwrap()
}

fn has(snapshot: &WorkspaceSnapshot, path: &str) -> bool {
    snapshot
        .inputs
        .contains_key(&SourcePath::new(path).unwrap())
}

// @mara verifies REQ-WORKSPACE-CHANGES
// @mara verifies ADR-OPTIONAL-GIT
#[test]
fn an_ignore_file_that_is_a_pipe_does_not_block_or_hide_inputs() {
    for in_git in [false, true] {
        for linked in [false, true] {
            let scratch = TempDir::new().unwrap();
            let root = scratch.path().join("root");
            populate(&root);
            write(&root, "src/.gitignore", "same.rs\n");
            write(&root, "data/.gitignore", "*.tmp\n!keep.tmp\n");
            write(&root, "data/drop.tmp", "1");
            write(&root, "data/keep.tmp", "1");
            write(&root, "tracked.log", "1");
            if in_git {
                git(&root, &["init", "-q"]);
                git(&root, &["add", "-f", "tracked.log", "src/.gitignore"]);
                write(&root, "embedded/.gitignore", "*.rs\n");
                write(&root, "embedded/lib.rs", "fn embedded() {}\n");
                git(&root.join("embedded"), &["init", "-q"]);
                git(&root.join("embedded"), &["add", "-f", "."]);
            }
            let before = capture(&root);
            assert!(!has(&before, "src/same.rs"));

            let source = root.join("src/.gitignore");
            fs::remove_file(&source).unwrap();
            let pipe = if linked {
                let pipe = scratch.path().join("pipe");
                symlink(&pipe, &source).unwrap();
                pipe
            } else {
                source
            };
            mkfifo(&pipe);
            let after = capture_in_time(&root, &[&pipe]);
            // The pipe supplies no rules. The other ignore files still apply.
            for (path, listed) in [
                ("src/same.rs", true),
                ("data/keep.tmp", true),
                ("data/drop.tmp", false),
                ("debug.log", false),
                ("target/debug/out", false),
                ("tracked.log", in_git),
                ("embedded/lib.rs", in_git),
            ] {
                assert_eq!(has(&after, path), listed, "{path} {in_git} {linked}");
            }
        }
    }
}

// @mara verifies ADR-OPTIONAL-GIT
#[test]
fn ignore_files_outside_a_copied_workspace_are_not_read() {
    let scratch = TempDir::new().unwrap();
    let root = scratch.path().join("root");
    populate(&root);
    let pipe = scratch.path().join(".gitignore");
    mkfifo(&pipe);
    let snapshot = capture_in_time(&root, &[&pipe]);
    assert!(has(&snapshot, "src/same.rs"));
    assert!(!has(&snapshot, "debug.log"));
}

// @mara verifies REQ-WORKSPACE-CHANGES
// @mara verifies ADR-OPTIONAL-GIT
#[test]
fn a_git_exclude_file_that_is_a_pipe_does_not_block_or_hide_inputs() {
    for configured in [false, true] {
        let scratch = TempDir::new().unwrap();
        let root = scratch.path().join("root");
        populate(&root);
        git(&root, &["init", "-q"]);
        let info = root.join(".git/info/exclude");
        write(&root, ".git/info/exclude", "same.rs\n");
        let pipe = if configured {
            git(&root, &["config", "core.excludesFile", "../excludes"]);
            scratch.path().join("excludes")
        } else {
            info.clone()
        };
        assert!(!has(&capture(&root), "src/same.rs"));
        fs::remove_file(info).unwrap();
        mkfifo(&pipe);
        let snapshot = capture_in_time(&root, &[&pipe]);
        assert!(has(&snapshot, "src/same.rs"));
        assert!(!has(&snapshot, "debug.log"));
        assert!(!has(&snapshot, "target/debug/out"));
    }
}

// @mara verifies REQ-WORKSPACE-CHANGES
#[test]
fn a_cache_marker_that_is_a_pipe_does_not_block() {
    let scratch = TempDir::new().unwrap();
    populate(scratch.path());
    let marker = scratch.path().join("src/CACHEDIR.TAG");
    let made = Command::new("mkfifo").arg(&marker).status().unwrap();
    assert!(made.success());
    for in_git in [false, true] {
        if in_git {
            git(scratch.path(), &["init", "-q"]);
        }
        let (send, receive) = mpsc::channel();
        let root = scratch.path().to_path_buf();
        thread::spawn(move || send.send(capture(&root)));
        let snapshot = receive
            .recv_timeout(Duration::from_secs(10))
            .expect("the capture must not wait for a writer");
        let same = SourcePath::new("src/same.rs").unwrap();
        assert!(snapshot.inputs.contains_key(&same));
    }
}

// @mara verifies ADR-OPTIONAL-GIT
#[test]
fn a_broken_checkout_and_a_missing_workspace_are_errors() {
    let scratch = TempDir::new().unwrap();
    let missing = WorkspaceSnapshot::capture(scratch.path(), None, None, &[]);
    assert!(matches!(missing, Err(SnapshotError::Io { .. })));
    populate(scratch.path());
    write(scratch.path(), ".git", "gitdir: nowhere\n");
    let broken = WorkspaceSnapshot::capture(scratch.path(), None, None, &[]);
    assert!(
        matches!(broken, Err(SnapshotError::Git { .. })),
        "{broken:?}"
    );
}

/// The inputs of a request with these options, by the directories that `Workspace` found for it.
fn requested(directory: &Path, options: &[&str]) -> WorkspaceSnapshot {
    let request = Nextest {
        working_directory: directory.into(),
        environment: BTreeMap::from([("CARGO_TARGET_DIR".into(), None)]),
        common_args: options.iter().map(Into::into).collect(),
        filter_args: vec![],
    };
    let workspace = Workspace::read(&request).unwrap();
    WorkspaceSnapshot::capture(&workspace.root, None, None, &workspace.output_directories).unwrap()
}

// @mara verifies REQ-UNCERTAIN-CHANGES
#[test]
fn a_line_shift_shows_through_a_function_of_another_package_that_reports_its_caller() {
    let scratch = TempDir::new().unwrap();
    let root = scratch.path();
    write(root, "Cargo.toml", "[workspace]\n");
    let tracked = "#[track_caller]\npub fn here() -> u32 { 1 }\n";
    write(root, "crates/z/src/lib.rs", tracked);
    let caller = "fn reads() -> u32 { z::here() }\nfn plain() -> u32 { 1 }\n";
    let other = "use z::here;\nfn other() -> u32 { 1 }\n";
    let populate = |shift: &str| {
        write(root, "crates/a/src/lib.rs", &format!("{shift}{caller}"));
        write(root, "crates/a/src/other.rs", &format!("{shift}{other}"));
    };
    populate("");
    let before = capture(root);
    populate("\n");

    let changes = before.changes_to(&capture(root)).unwrap();
    let changes = changes.into_iter().map(|(path, change)| match change {
        InputChange::Modified(Some(rust)) => (path, rust),
        change => panic!("{change:?}"),
    });
    let path = |path| SourcePath::new(path).unwrap();
    let reads = ItemId {
        source: path("crates/a/src/lib.rs"),
        qualified_name: "reads".into(),
    };
    let position = Uncertainty::Position {
        item: Some(reads),
        evidence: PositionEvidence::Explicit,
    };
    let observed = SourceChanges {
        uncertain: [position].into(),
        ..Default::default()
    };
    // Nothing observes the shift in the other file.
    let expected = [
        (path("crates/a/src/lib.rs"), observed),
        (path("crates/a/src/other.rs"), SourceChanges::default()),
    ];
    assert_eq!(Vec::from_iter(changes), expected);
}

// @mara verifies REQ-WORKSPACE-CHANGES
#[test]
fn only_the_exact_target_directory_is_left_out() {
    let scratch = tempfile::tempdir().unwrap();
    let base = scratch.path().canonicalize().unwrap();
    let root = base.join("ws");
    let package = |name: &str| format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\n");
    let manifest = package("app") + "\n[workspace]\nmembers = [\"crates/member\"]\n";
    write(&root, "Cargo.toml", &manifest);
    write(&root, "crates/member/Cargo.toml", &package("member"));
    write(&root, "crates/member/src/lib.rs", "");
    for path in [
        "src/lib.rs",
        "target/a",
        "target-b/a",
        "nested/target/a",
        "out/a",
    ] {
        write(&root, path, "");
    }
    symlink("src", root.join("link")).unwrap();
    symlink("ws", base.join("alias")).unwrap();
    let is_input = |options: &[&str], path: &str| has(&requested(&root, options), path);

    assert!(!is_input(&[], "target/a"));
    for path in ["target-b/a", "nested/target/a", "out/a", "src/lib.rs"] {
        assert!(is_input(&[], path), "{path}");
    }
    let setting = "--config=build.target-dir=\"nested/../out\"";
    assert!(!is_input(&[setting], "out/a"));
    assert!(is_input(&[setting], "target/a"));
    assert!(!is_input(&["--target-dir", "nested/../out"], "out/a"));
    // The workspace can be named through a link.
    let manifest = base.join("alias/Cargo.toml");
    let manifest = ["--manifest-path", manifest.to_str().unwrap()];
    assert!(!is_input(&manifest, "target/a"));

    // None of these may hide a source.
    for directory in [".", "..", "link", "link/../src", "src/.."] {
        let options = ["--target-dir", directory];
        assert!(is_input(&options, "src/lib.rs"), "{directory}");
        assert!(is_input(&options, "link"), "{directory}");
    }

    for directory in ["crates", "crates/member"] {
        let options = ["--target-dir", directory];
        assert!(
            is_input(&options, "crates/member/src/lib.rs"),
            "{directory}"
        );
    }

    // Git tracks one file in the directory, so that one stays an input.
    git(&root, &["init", "-q"]);
    write(&root, "target/tracked", "");
    git(&root, &["add", "target/tracked"]);
    assert!(is_input(&[], "target/tracked"));
    assert!(!is_input(&[], "target/a"));

    // A link in place of the directory is an input, and what it names is no output directory.
    fs::remove_dir_all(root.join("target")).unwrap();
    symlink("out", root.join("target")).unwrap();
    assert!(is_input(&[], "target"));
    assert!(is_input(&[], "out/a"));
}
