use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Barrier;
use std::sync::atomic::{AtomicBool, Ordering};
use std::{env, thread};

use cargo_ripple::PackageName;
use cargo_ripple::baseline::store::{
    BaselineFiles, DEFAULT_PATH, StoreError, load, publish, read_header,
};
use cargo_ripple::baseline::{
    Baseline, BuildScripts, Context, Gap, Gaps, Hits, Identity, InputName, Link, Refresh, Revision,
    ScriptInputs, TestCoverage, TestEvidence, Value,
};
use cargo_ripple::build::ArtifactId;
use cargo_ripple::items::rust::RustSource;
use cargo_ripple::items::workspace::{Input, PathBaseMismatch, WorkspaceSnapshot};
use cargo_ripple::items::{ItemHash, ItemId, SourcePath};
use cargo_ripple::nextest::{TestBinaryId, TestId};
use rusqlite::Connection;
use tempfile::TempDir;

/// Every property that the store keeps for a function appears at least once.
const SOURCE: &str = r#"
#[macro_use]
mod macros;
macro_rules! twice { ($e:expr) => { $e + $e }; }
pub const fn limit() -> u8 { 3 }
#[cfg(unix)]
fn name() -> &'static str { "unix" }
#[cfg(not(unix))]
fn name() -> &'static str { "other" }
fn place() -> u32 { twice!(line!()) }
#[tracing::instrument]
fn traced() {}
fn local() { struct A; impl Drop for A { fn drop(&mut self) {} } }
trait Read { fn read(&self) -> u8 { 1 } }
impl Read for u8 { fn read(&self) -> u8 { *self } }
"#;

fn path(text: impl AsRef<Path>) -> SourcePath {
    SourcePath::new(text).unwrap()
}

fn package() -> PackageName {
    PackageName("io".into())
}

fn binary() -> TestBinaryId {
    TestBinaryId {
        package: package(),
        nextest_id: "io::it".into(),
    }
}

fn test_id(name: &str) -> TestId {
    TestId {
        binary: binary(),
        name: name.into(),
    }
}

fn hash(byte: u8) -> ItemHash {
    ItemHash::new([byte; 32]).unwrap()
}

fn hits() -> Hits {
    let item = |name: &str| ItemId {
        source: path("src/lib.rs"),
        qualified_name: name.into(),
    };
    Hits {
        items: BTreeMap::from([
            (item("name"), [hash(1), hash(2)].into()),
            (item("place"), [hash(1)].into()),
            (item("unknown"), BTreeSet::new()),
        ]),
        programs: BTreeSet::from([
            ArtifactId::Test(binary()),
            ArtifactId::Executable {
                package: package(),
                target: "io".into(),
            },
            ArtifactId::Example {
                package: package(),
                target: "io".into(),
            },
        ]),
        files: [path("build.rs"), path(OsStr::from_bytes(b"src/\xff.rs"))].into(),
    }
}

fn script(named: &[&str], roots: &[&str], modules: &[&str], names_nothing: bool) -> ScriptInputs {
    let paths = |texts: &[&str]| texts.iter().map(PathBuf::from).collect();
    ScriptInputs {
        named: paths(named),
        roots: paths(roots),
        modules: paths(modules),
        names_nothing,
    }
}

/// `digit` tells apart baselines collected at different revisions.
fn baseline(digit: char) -> Baseline {
    let revision = |length| Revision::new(&digit.to_string().repeat(length)).unwrap();
    let rust = |name: &str, text: &str| {
        let source = RustSource::parse(path(name), text.as_bytes());
        (path(name), Input::Rust(source))
    };
    let mut fewer = hits();
    fewer.items.pop_last();
    fewer.programs.pop_last();
    let gaps = [
        Gap::NoProfile,
        Gap::UnusableProfile,
        Gap::LostHits,
        Gap::UnresolvedSource,
        Gap::OutsideRoot,
    ];
    let tests = [
        ("complete", TestCoverage::Complete(hits()), None),
        ("empty", TestCoverage::Complete(Hits::default()), None),
        (
            "incomplete",
            TestCoverage::Incomplete {
                known: fewer,
                gaps: Gaps::new(gaps).unwrap(),
            },
            Some(revision(40)),
        ),
        (
            "missing",
            TestCoverage::Missing {
                gaps: Gaps::new([Gap::NoProfile]).unwrap(),
            },
            Some(revision(64)),
        ),
    ];
    Baseline {
        path_base: "crates/io".into(),
        context: Context(BTreeMap::from([
            (InputName::Toolchain, Value::Text("rustc 1.90.0".into())),
            (
                InputName::Environment("TMPDIR".into()),
                Value::digest_of("/tmp"),
            ),
        ])),
        refresh: Refresh {
            at: 1_800_000_000,
            revision: Some(revision(40)),
        },
        inputs: BTreeMap::from([
            rust("src/lib.rs", SOURCE),
            rust("src/broken.rs", "fn {"),
            rust("src/empty.rs", ""),
            (path("Cargo.lock"), Input::Other(hash(7))),
        ]),
        scripts: BuildScripts {
            packages: BTreeMap::from([
                (
                    PathBuf::new(),
                    script(&["", "data"], &["build.rs"], &["schema.rs"], false),
                ),
                ("../outside".into(), script(&[], &[], &[], true)),
            ]),
            unlisted: BTreeMap::from([(path("data/local.key"), hash(8))]),
        },
        compiled: BTreeMap::from([(
            path(OsStr::from_bytes(b"src/\xff.in")),
            ["".into(), "../one".into()].into(),
        )]),
        links: BTreeMap::from([(
            path(OsStr::from_bytes(b"src/\xff.in")),
            Link {
                target: OsStr::from_bytes(b"../one/\xfe.in").into(),
                leads_to_rust: true,
            },
        )]),
        tests: tests
            .into_iter()
            .map(|(name, coverage, origin)| (test_id(name), TestEvidence { coverage, origin }))
            .collect(),
    }
}

/// Also shows what the identity leaves out, such as the time and the parser's message.
fn everything(baseline: &Baseline) -> String {
    format!("{baseline:#?}")
}

fn names(directory: &Path) -> Vec<String> {
    let entries = fs::read_dir(directory).unwrap();
    let mut names: Vec<_> = entries
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn directory() -> (TempDir, PathBuf) {
    let directory = TempDir::new().unwrap();
    let file = directory.path().join(DEFAULT_PATH);
    (directory, file)
}

// @mara verifies ADR-BASELINE-VALUE
// @mara verifies REQ-BASELINE-IDENTITY
#[test]
fn a_published_baseline_reads_back_whole() {
    let (_directory, file) = directory();
    assert!(load(&file).unwrap().is_none());
    assert!(read_header(&file).unwrap().is_none());

    let original = baseline('a');
    let identity = publish(&file, &original, None).unwrap();
    assert_eq!(identity, original.identity());
    let stored = load(&file).unwrap().unwrap();
    assert_eq!(everything(&stored), everything(&original));
    assert_eq!(read_header(&file).unwrap().unwrap(), original.header());

    // A replacement leaves nothing of the previous rows, and the time alone keeps the identity.
    let mut without_git = baseline('b');
    without_git.refresh.revision = None;
    without_git.tests.pop_first();
    let replaced = publish(&file, &without_git, Some(identity)).unwrap();
    assert_ne!(replaced, identity);
    without_git.refresh.at += 60;
    assert_eq!(
        publish(&file, &without_git, Some(replaced)).unwrap(),
        replaced
    );
    let stored = load(&file).unwrap().unwrap();
    assert_eq!(everything(&stored), everything(&without_git));
}

// @mara verifies REQ-READ-ONLY
#[test]
fn reading_creates_no_file() {
    // The characters have a meaning in the URI that opens the database.
    let directory = TempDir::with_prefix("a?b#c%20d ").unwrap();
    let file = directory.path().join("baseline.sqlite");
    publish(&file, &baseline('a'), None).unwrap();
    let before = (names(directory.path()), fs::read(&file).unwrap());
    assert_eq!(before.0, ["baseline.sqlite", "baseline.sqlite.lock"]);

    // Creating even a temporary file here fails.
    let mode = |mode| fs::set_permissions(directory.path(), fs::Permissions::from_mode(mode));
    mode(0o555).unwrap();
    let read = (read_header(&file), load(&file));
    mode(0o755).unwrap();
    assert!(read.0.unwrap().is_some() && read.1.unwrap().is_some());
    assert_eq!(before, (names(directory.path()), fs::read(&file).unwrap()));
}

// @mara verifies REQ-FORMAT-VERSIONS
// @mara verifies ADR-PUBLISH-RENAME
#[test]
fn a_file_of_another_format_is_neither_read_nor_replaced() {
    let (_directory, file) = directory();
    let identity = publish(&file, &baseline('a'), None).unwrap();
    let sql = |file: &Path, sql: &str| {
        Connection::open(file).unwrap().execute_batch(sql).unwrap();
    };
    let refuse = |expected: fn(&StoreError) -> bool| {
        let before = fs::read(&file).unwrap();
        let errors = [
            read_header(&file).unwrap_err(),
            load(&file).unwrap_err(),
            publish(&file, &baseline('b'), None).unwrap_err(),
            publish(&file, &baseline('b'), Some(identity)).unwrap_err(),
        ];
        for error in errors {
            assert!(expected(&error), "{error:?}");
        }
        assert_eq!(fs::read(&file).unwrap(), before);
    };

    // The check must come first. No table of the other version has to exist.
    sql(&file, "PRAGMA user_version = 1; DROP TABLE snapshot;");
    refuse(|error| matches!(error, StoreError::Version { found: 1, .. }));

    fs::remove_file(&file).unwrap();
    sql(
        &file,
        "PRAGMA user_version = 3; CREATE TABLE snapshot (identity);",
    );
    refuse(|error| matches!(error, StoreError::NotABaseline(_)));

    for content in ["", "coverage from another tool\n"] {
        fs::write(&file, content).unwrap();
        refuse(|error| matches!(error, StoreError::NotABaseline(_)));
    }
}

// @mara verifies ADR-EVIDENCE-IDENTITY
// @mara verifies ADR-PUBLISH-RENAME
#[test]
fn loading_rejects_content_that_does_not_match_the_identity() {
    let (_directory, file) = directory();
    let edits = [
        "UPDATE item SET name = 'other' WHERE name = 'place'",
        "DELETE FROM item_hit WHERE test = 0",
        "DELETE FROM function WHERE position = 0",
        "DELETE FROM compiled WHERE package = x''",
        "UPDATE link SET target = x'61'",
        "UPDATE link SET leads_to_rust = 0",
        "UPDATE test SET coverage = 'complete' WHERE coverage = 'incomplete'",
        "UPDATE input SET path = x'2f657463'",
        "UPDATE script SET kind = 'module' WHERE path = CAST('data' AS BLOB)",
        "UPDATE script SET kind = 'module' WHERE kind = 'root'",
        "UPDATE script SET kind = 'other' WHERE kind = 'package'",
        "DELETE FROM unlisted",
    ];
    for edit in edits {
        let _ = fs::remove_file(&file);
        let original = baseline('a');
        publish(&file, &original, None).unwrap();
        let changed = Connection::open(&file).unwrap().execute(edit, []).unwrap();
        assert!(changed > 0, "{edit}");
        let error = load(&file).unwrap_err();
        assert!(
            matches!(error, StoreError::Damaged { .. }),
            "{edit}: {error:?}"
        );
        // The header needs none of the damaged rows.
        let header = read_header(&file).unwrap().unwrap();
        assert_eq!(header.identity, original.identity());
        refuses_to_replace(&file, header.identity);
    }

    // A copy that stopped halfway.
    fs::remove_file(&file).unwrap();
    publish(&file, &baseline('a'), None).unwrap();
    let whole = fs::read(&file).unwrap();
    fs::write(&file, &whole[..whole.len() / 2]).unwrap();
    let error = load(&file).unwrap_err();
    assert!(matches!(error, StoreError::Damaged { .. }), "{error:?}");
    refuses_to_replace(&file, baseline('a').identity());
}

fn refuses_to_replace(damaged: &Path, started_from: Identity) {
    let before = fs::read(damaged).unwrap();
    let error = publish(damaged, &baseline('b'), Some(started_from)).unwrap_err();
    assert!(matches!(error, StoreError::Damaged { .. }), "{error:?}");
    assert_eq!(fs::read(damaged).unwrap(), before);
}

fn git(directory: &Path, arguments: &[&str]) {
    let output = Command::new("git")
        .arg("-C")
        .arg(directory)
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

fn tree(in_git: bool) -> TempDir {
    let tree = TempDir::new().unwrap();
    let write = |path: &str, text: &str| {
        let path = tree.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    };
    write(".gitignore", "target/\n");
    write("tools/.gitignore", "target/\n");
    write("Cargo.toml", "[workspace]\n");
    write("shared.txt", "outside the nested workspace\n");
    write("tools/Cargo.toml", "[workspace]\n");
    write("tools/src/lib.rs", SOURCE);
    if in_git {
        git(tree.path(), &["init", "-q"]);
    }
    tree
}

// @mara verifies REQ-PATH-BASE
#[test]
fn a_copy_serves_an_equivalent_tree_at_another_path() {
    for (in_git, path_base, source) in [
        (true, "tools", "tools/src/lib.rs"),
        (false, "", "src/lib.rs"),
    ] {
        let (first, second) = (tree(in_git), tree(in_git));
        let workspace = |tree: &TempDir| tree.path().join("tools");
        let collected = WorkspaceSnapshot::capture(&workspace(&first), None, None, &[]).unwrap();
        assert_eq!(collected.workspace, Path::new(path_base));
        let mut original = baseline('a');
        original.path_base = collected.workspace;
        original.inputs = collected.inputs;
        let file = workspace(&first).join(DEFAULT_PATH);
        let identity = publish(&file, &original, None).unwrap();

        let copy = workspace(&second).join(DEFAULT_PATH);
        fs::create_dir_all(copy.parent().unwrap()).unwrap();
        fs::copy(&file, &copy).unwrap();
        drop(first);
        let loaded = load(&copy).unwrap().unwrap();
        assert_eq!(loaded.identity(), identity);
        let stored = WorkspaceSnapshot {
            root: second.path().into(),
            workspace: loaded.path_base,
            inputs: loaded.inputs,
            baseline_files: BTreeSet::new(),
        };
        let changes = |workspace: &Path| {
            let current = WorkspaceSnapshot::capture(workspace, None, None, &[]).unwrap();
            let changes = stored.changes_to(&current)?;
            Ok::<_, PathBaseMismatch>(changes.into_keys().collect::<Vec<_>>())
        };
        assert_eq!(changes(&workspace(&second)), Ok(vec![]));
        fs::write(workspace(&second).join("src/lib.rs"), "fn edited() {}").unwrap();
        assert_eq!(changes(&workspace(&second)), Ok(vec![path(source)]));

        // The outer workspace of the same checkout names its paths from another base.
        if in_git {
            assert!(changes(second.path()).is_err());
        }
    }
}

/// The tree has no ignore rule and no cache marker, so nothing else keeps the files out.
// @mara verifies REQ-WORKSPACE-CHANGES
// @mara verifies ADR-BASELINE-VALUE
#[test]
fn a_baseline_inside_the_tree_is_not_an_input() {
    for (in_git, tracked) in [(false, false), (true, false), (true, true)] {
        for place in [DEFAULT_PATH, "coverage.sqlite"] {
            let new_tree = || {
                let tree = TempDir::new().unwrap();
                fs::create_dir(tree.path().join("src")).unwrap();
                fs::write(tree.path().join("Cargo.toml"), "[workspace]\n").unwrap();
                fs::write(tree.path().join("src/lib.rs"), SOURCE).unwrap();
                if in_git {
                    git(tree.path(), &["init", "-q"]);
                }
                tree
            };
            let (first, second) = (new_tree(), new_tree());
            let file = first.path().join(place);
            let files = BaselineFiles::of(&file).unwrap();
            let collected =
                WorkspaceSnapshot::capture(first.path(), None, Some(&files), &[]).unwrap();
            let mut original = baseline('a');
            original.path_base = collected.workspace;
            original.inputs = collected.inputs;
            publish(&file, &original, None).unwrap();

            let root = second.path();
            let copy = root.join(place);
            fs::create_dir_all(copy.parent().unwrap()).unwrap();
            fs::copy(&file, &copy).unwrap();
            let name = copy.file_name().unwrap().to_str().unwrap();
            let beside = |name: String| copy.with_file_name(name);
            for suffix in [".lock", "-wal", "-journal", "-shm"] {
                fs::write(beside(format!("{name}{suffix}")), "").unwrap();
            }
            fs::write(beside(format!(".{name}.partial")), "unfinished").unwrap();
            if tracked {
                git(root, &["add", "-f", "."]);
            }

            let loaded = load(&copy).unwrap().unwrap();
            let mut stored = WorkspaceSnapshot {
                root: root.into(),
                workspace: loaded.path_base,
                inputs: loaded.inputs,
                baseline_files: BTreeSet::new(),
            };
            let changes = |stored: &WorkspaceSnapshot| {
                let files = BaselineFiles::of(&copy).unwrap();
                let current =
                    WorkspaceSnapshot::capture(root, Some(stored), Some(&files), &[]).unwrap();
                let changes = stored.changes_to(&current).unwrap();
                changes.into_keys().collect::<Vec<_>>()
            };
            assert_eq!(changes(&stored), [], "{in_git} {tracked} {place}");

            // An earlier Ripple stored these paths, whether they still exist or not.
            let gone = format!("{place}.lock");
            fs::remove_file(root.join(&gone)).unwrap();
            for own in [place, &gone] {
                stored.inputs.insert(path(own), Input::Other(hash(9)));
            }
            assert_eq!(changes(&stored), [], "{in_git} {tracked} {place}");
        }
    }
}

/// Only the exact paths of the baseline are left out, whatever another path leads to.
// @mara verifies REQ-WORKSPACE-CHANGES
// @mara verifies ADR-COLLECTION-INPUTS
#[test]
fn a_path_that_only_resembles_or_reaches_the_baseline_is_an_input() {
    let tree = TempDir::new().unwrap();
    let root = fs::canonicalize(tree.path()).unwrap();
    let write = |name: &str| fs::write(root.join(name), name).unwrap();
    let inputs = |baseline: &str| {
        let files = BaselineFiles::of(&root.join(baseline)).unwrap();
        let snapshot = WorkspaceSnapshot::capture(&root, None, Some(&files), &[]).unwrap();
        let names = snapshot.inputs.into_keys();
        let names = names.map(|path| path.as_path().to_str().unwrap().to_owned());
        names.collect::<BTreeSet<_>>()
    };
    let mut expected = BTreeSet::new();
    fs::create_dir(root.join("sub")).unwrap();
    for name in [
        "Cargo.toml",
        "Cargo.lock",
        "settings.txt",
        "coverage.sqlite.txt",
        ".coverage.sqlite.partial-settings.txt",
        ".coverage.sqlite.partial-a1B2c",
        ".coverage.sqlite.partial-a1B2c3d",
        ".coverage.sqlite.partial-a1B2c_",
        ".coverage.sqlite.partial-a1B2c3",
        ".coverage.sqlite.partial-config",
        "alias.lock",
        "sub/coverage.sqlite",
        "sub/.coverage.sqlite.partial-a1B2c3",
    ] {
        write(name);
        expected.insert(name.to_owned());
    }
    write("coverage.sqlite");
    write(".coverage.sqlite.partial");
    symlink("settings.txt", root.join("coverage.sqlite-shm")).unwrap();
    symlink("coverage.sqlite", root.join("link")).unwrap();
    fs::hard_link(root.join("coverage.sqlite"), root.join("hard")).unwrap();
    expected.extend(["link", "hard"].map(String::from));
    for baseline in ["coverage.sqlite", "sub/../coverage.sqlite"] {
        assert_eq!(inputs(baseline), expected, "{baseline}");
    }
    // `..` above the root of the file system leads nowhere else.
    let above = format!("/..{}/coverage.sqlite", root.display());
    assert_eq!(inputs(&above), expected);

    // Ripple locks the file that the link names. The names beside the link are inputs.
    symlink("coverage.sqlite", root.join("alias")).unwrap();
    expected.insert("alias".into());
    assert_eq!(inputs("alias"), expected);
    fs::remove_file(root.join("alias")).unwrap();
    expected.remove("alias");

    // The lock of this baseline would be the lockfile of Cargo.
    write("Cargo");
    let found = inputs("Cargo");
    assert!(found.contains("Cargo.lock") && !found.contains("Cargo"));

    // Here `..` leads out of the target of the link, not back to the root.
    let outside = TempDir::new().unwrap();
    symlink(outside.path(), root.join("away")).unwrap();
    assert!(inputs("away/../coverage.sqlite").contains("coverage.sqlite"));
}

// @mara verifies REQ-PUBLISH-BASELINE
#[test]
fn a_failed_save_keeps_the_previous_baseline() {
    let (_directory, file) = directory();
    let identity = publish(&file, &baseline('a'), None).unwrap();
    let before = (names(file.parent().unwrap()), fs::read(&file).unwrap());

    // SQLite has no integer this large.
    let mut unwritable = baseline('b');
    unwritable.refresh.at = u64::MAX;
    // Every row is written, but no reader could rebuild this file's functions.
    let mut unreadable = baseline('b');
    let Some(Input::Rust(source)) = unreadable.inputs.get_mut(&path("src/lib.rs")) else {
        panic!("no Rust input");
    };
    source.items = RustSource::parse(path("src/other.rs"), SOURCE.as_bytes()).items;

    for failing in [unwritable, unreadable] {
        let error = publish(&file, &failing, Some(identity)).unwrap_err();
        assert!(matches!(error, StoreError::Write { .. }), "{error:?}");
        let after = (names(file.parent().unwrap()), fs::read(&file).unwrap());
        assert_eq!(after, before);
    }
    publish(&file, &baseline('b'), Some(identity)).unwrap();
}

const CHILD: &str = "RIPPLE_TEST_PUBLISH_TO";

/// Run one test of this binary again as a child whose files can grow only to a few blocks.
fn publish_with_little_space(test: &str, file: &Path, setup: &str, blocks: u32) -> Output {
    Command::new("sh")
        .arg("-c")
        .arg(format!(
            "ulimit -c 0; {setup} ulimit -f {blocks}; exec \"$0\" \"$@\""
        ))
        .arg(env::current_exe().unwrap())
        .args([test, "--exact", "--nocapture"])
        .env(CHILD, file)
        .output()
        .unwrap()
}

/// Large enough that SQLite writes it in many steps.
fn large(digit: char) -> Baseline {
    let mut baseline = baseline(digit);
    for index in 0..4000 {
        let content = Input::Other(hash(9));
        baseline
            .inputs
            .insert(path(format!("data/{index:0100}")), content);
    }
    baseline
}

fn leftovers(file: &Path) -> Vec<PathBuf> {
    let directory = file.parent().unwrap();
    let names = names(directory);
    let partial = names.iter().filter(|name| name.contains(".partial"));
    partial.map(|name| directory.join(name)).collect()
}

// @mara verifies REQ-PUBLISH-BASELINE
// @mara verifies ADR-PUBLISH-RENAME
#[test]
fn an_interrupted_write_keeps_the_previous_baseline() {
    if let Some(file) = env::var_os(CHILD) {
        let _ = publish(file.as_ref(), &large('b'), Some(baseline('a').identity()));
        return;
    }
    let (_directory, file) = directory();
    let identity = publish(&file, &baseline('a'), None).unwrap();
    let before = fs::read(&file).unwrap();
    let test = "an_interrupted_write_keeps_the_previous_baseline";
    for blocks in [1, 100, 400] {
        // The kernel kills the child at the first write past the limit.
        let output = publish_with_little_space(test, &file, "", blocks);
        assert!(output.status.signal().is_some(), "{output:?}");
        assert_eq!(fs::read(&file).unwrap(), before);
        assert!(load(&file).unwrap().is_some());
        // Each child replaces what the one before it left.
        assert_eq!(leftovers(&file).len(), 1);
    }
    // The dead writers hold no lock.
    let replaced = publish(&file, &baseline('b'), Some(identity)).unwrap();
    assert_eq!(leftovers(&file), Vec::<PathBuf>::new());
    assert_eq!(load(&file).unwrap().unwrap().identity(), replaced);
}

const PARTIAL: &str = ".baseline.sqlite.partial";

// @mara verifies REQ-PUBLISH-BASELINE
// @mara verifies REQ-READ-ONLY
// @mara verifies ADR-PUBLISH-RENAME
#[test]
fn only_a_publication_replaces_what_a_killed_writer_left() {
    let (_directory, file) = directory();
    let identity = publish(&file, &baseline('a'), None).unwrap();
    let store = file.parent().unwrap();
    let whole = fs::read(&file).unwrap();
    let abandoned = store.join(PARTIAL);

    // A writer can stop before its first write, during a later one, or before the rename.
    for content in [&whole[..0], &whole[..whole.len() / 2], &whole[..]] {
        fs::write(&abandoned, content).unwrap();
        read_header(&file).unwrap().unwrap();
        load(&file).unwrap().unwrap();
        // A refused writer changes nothing.
        let stale = publish(&file, &baseline('b'), None).unwrap_err();
        assert!(matches!(stale, StoreError::Stale { .. }), "{stale:?}");
        assert_eq!(fs::read(&abandoned).unwrap(), content);

        publish(&file, &baseline('a'), Some(identity)).unwrap();
        assert_eq!(names(store), ["baseline.sqlite", "baseline.sqlite.lock"]);
        assert_eq!(load(&file).unwrap().unwrap().identity(), identity);
    }
}

// @mara verifies REQ-PUBLISH-BASELINE
// @mara verifies ADR-PUBLISH-RENAME
#[test]
fn publishing_follows_no_link_at_the_names_of_its_own_files() {
    let (directory, file) = directory();
    let identity = publish(&file, &baseline('a'), None).unwrap();
    let target = directory.path().join("target.txt");
    fs::write(&target, "").unwrap();

    let abandoned = file.with_file_name(PARTIAL);
    symlink(&target, &abandoned).unwrap();
    let replaced = publish(&file, &baseline('b'), Some(identity)).unwrap();
    assert!(fs::symlink_metadata(&abandoned).is_err());
    assert!(fs::symlink_metadata(&file).unwrap().is_file());
    assert_eq!(load(&file).unwrap().unwrap().identity(), replaced);

    let lock = file.with_file_name("baseline.sqlite.lock");
    fs::remove_file(&lock).unwrap();
    symlink(&target, &lock).unwrap();
    let error = publish(&file, &baseline('a'), Some(replaced)).unwrap_err();
    assert!(matches!(error, StoreError::Io { .. }), "{error:?}");
    assert_eq!(load(&file).unwrap().unwrap().identity(), replaced);
    assert_eq!(fs::read(&target).unwrap(), b"");
}

// @mara verifies REQ-PUBLISH-BASELINE
// @mara verifies ADR-PUBLISH-RENAME
#[test]
fn a_directory_at_the_temporary_name_fails_the_publication() {
    let (_directory, file) = directory();
    let identity = publish(&file, &baseline('a'), None).unwrap();
    let occupied = file.with_file_name(PARTIAL);
    fs::create_dir(&occupied).unwrap();
    let error = publish(&file, &baseline('b'), Some(identity)).unwrap_err();
    assert!(error.to_string().contains(PARTIAL), "{error}");
    assert!(occupied.is_dir());
    assert_eq!(load(&file).unwrap().unwrap().identity(), identity);
}

// @mara verifies REQ-PUBLISH-BASELINE
// @mara verifies ADR-PUBLISH-RENAME
#[test]
fn a_journal_beside_the_temporary_name_is_kept_and_refused() {
    let (_directory, file) = directory();
    let identity = publish(&file, &baseline('a'), None).unwrap();
    for suffix in ["-wal", "-journal"] {
        let journal = file.with_file_name(format!("{PARTIAL}{suffix}"));
        fs::write(&journal, "from another program").unwrap();
        let error = publish(&file, &baseline('b'), Some(identity)).unwrap_err();
        assert!(matches!(error, StoreError::Unsettled { .. }), "{error:?}");
        assert_eq!(fs::read(&journal).unwrap(), b"from another program");
        assert_eq!(load(&file).unwrap().unwrap().identity(), identity);
        // A link at the temporary name does not move the journals that count.
        let partial = file.with_file_name(PARTIAL);
        symlink(file.with_file_name("elsewhere"), &partial).unwrap();
        let error = publish(&file, &baseline('b'), Some(identity)).unwrap_err();
        assert!(matches!(error, StoreError::Unsettled { .. }), "{error:?}");
        assert_eq!(fs::read(&journal).unwrap(), b"from another program");
        fs::remove_file(&partial).unwrap();
        fs::remove_file(&journal).unwrap();
    }
}

// @mara verifies REQ-PUBLISH-BASELINE
#[test]
fn a_baseline_with_a_long_name_can_be_published() {
    let (directory, _) = directory();
    // File systems commonly allow 255 bytes.
    let file = directory.path().join("b".repeat(230));
    let identity = publish(&file, &baseline('a'), None).unwrap();
    assert_eq!(load(&file).unwrap().unwrap().identity(), identity);
}

// @mara verifies REQ-PUBLISH-BASELINE
// @mara verifies ADR-PUBLISH-RENAME
#[test]
fn a_writer_leaves_the_file_of_a_running_writer_alone() {
    let (_directory, file) = directory();
    let start = publish(&file, &baseline('a'), None).unwrap();
    // The second is ready in advance, so that it starts while the first still writes.
    let (first, second) = (large('b'), baseline('c'));
    let identity = first.identity();
    let replaced = thread::scope(|scope| {
        let running = scope.spawn(|| publish(&file, &first, Some(start)));
        // From then on, the first writer is between the creation and the rename.
        let has_content = |path: &PathBuf| fs::metadata(path).is_ok_and(|found| found.len() > 0);
        while !leftovers(&file).iter().any(has_content) && !running.is_finished() {
            thread::yield_now();
        }
        // This one succeeds only after the first has published, so it also replaces leftovers.
        let replaced = publish(&file, &second, Some(identity)).unwrap();
        assert_eq!(running.join().unwrap().unwrap(), identity);
        replaced
    });
    assert_eq!(leftovers(&file), Vec::<PathBuf>::new());
    assert_eq!(load(&file).unwrap().unwrap().identity(), replaced);
}

// @mara verifies REQ-PUBLISH-BASELINE
#[test]
fn a_write_that_runs_out_of_space_reports_it() {
    if let Some(file) = env::var_os(CHILD) {
        let from = Some(baseline('a').identity());
        let error = publish(file.as_ref(), &large('b'), from).unwrap_err();
        assert!(matches!(error, StoreError::Write { .. }), "{error:?}");
        return;
    }
    let (_directory, file) = directory();
    let identity = publish(&file, &baseline('a'), None).unwrap();
    let before = fs::read(&file).unwrap();
    let test = "a_write_that_runs_out_of_space_reports_it";
    // With the signal ignored, the write past the limit returns an error.
    let output = publish_with_little_space(test, &file, "trap '' XFSZ;", 100);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(fs::read(&file).unwrap(), before);
    assert_eq!(leftovers(&file), Vec::<PathBuf>::new());
    publish(&file, &baseline('b'), Some(identity)).unwrap();
}

// @mara verifies REQ-PUBLISH-BASELINE
// @mara verifies ADR-PUBLISH-RENAME
#[test]
fn one_of_several_competing_writers_wins() {
    let (_directory, file) = directory();
    let mut started_from = None;
    // The first round starts without a baseline.
    for _ in 0..5 {
        let writers = ['1', '2', '3', '4', '5', '6', '7', '8'];
        let barrier = Barrier::new(writers.len());
        let results: Vec<_> = thread::scope(|scope| {
            let compete = |digit| {
                let (file, barrier) = (&file, &barrier);
                scope.spawn(move || {
                    let mut baseline = baseline(digit);
                    // A round must not publish the identity that an earlier one started from.
                    baseline.path_base = format!("{started_from:?}").into();
                    barrier.wait();
                    publish(file, &baseline, started_from)
                })
            };
            let threads: Vec<_> = writers.into_iter().map(compete).collect();
            let join = |thread: thread::ScopedJoinHandle<_>| thread.join().unwrap();
            threads.into_iter().map(join).collect()
        });
        let won: Vec<_> = results.iter().flatten().copied().collect();
        assert_eq!(won.len(), 1, "{results:?}");
        for error in results.iter().filter_map(|result| result.as_ref().err()) {
            let StoreError::Stale { current, .. } = error else {
                panic!("{error:?}");
            };
            assert_eq!(*current, Some(won[0]));
        }
        assert_eq!(load(&file).unwrap().unwrap().identity(), won[0]);
        started_from = Some(won[0]);
    }
}

/// Also takes effect when a panic unwinds.
struct SetOnDrop<'a>(&'a AtomicBool);

impl Drop for SetOnDrop<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

// @mara verifies REQ-PUBLISH-BASELINE
#[test]
fn readers_and_copies_see_one_complete_baseline() {
    let (directory, file) = directory();
    let published = [large('a'), large('b')];
    let identities = published.each_ref().map(Baseline::identity);
    publish(&file, &published[0], None).unwrap();
    let done = AtomicBool::new(false);
    thread::scope(|scope| {
        // Without this, the readers of a failed run would never stop.
        let _finish = SetOnDrop(&done);
        let read = |copy: Option<PathBuf>| {
            let (file, done) = (&file, &done);
            move || {
                let mut reads = 0;
                while !done.load(Ordering::Relaxed) || reads == 0 {
                    let from = copy.as_ref().unwrap_or(file);
                    if copy.is_some() {
                        fs::copy(file, from).unwrap();
                    }
                    let identity = load(from).unwrap().unwrap().identity();
                    assert!(identities.contains(&identity));
                    let header = read_header(from).unwrap().unwrap();
                    assert!(identities.contains(&header.identity));
                    reads += 1;
                }
            }
        };
        scope.spawn(read(None));
        scope.spawn(read(Some(directory.path().join("copy.sqlite"))));
        for round in 0..20 {
            let next = &published[(round + 1) % 2];
            publish(&file, next, Some(identities[round % 2])).unwrap();
        }
    });
}

#[test]
fn publishing_through_a_link_replaces_its_target() {
    let (directory, file) = directory();
    let identity = publish(&file, &baseline('a'), None).unwrap();
    let link = directory.path().join("link.sqlite");
    symlink(&file, &link).unwrap();
    let replaced = publish(&link, &baseline('b'), Some(identity)).unwrap();
    assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
    assert_eq!(load(&file).unwrap().unwrap().identity(), replaced);
}

// @mara verifies REQ-PUBLISH-BASELINE
#[test]
fn publishing_leaves_every_other_file_alone() {
    let (_directory, file) = directory();
    let identity = publish(&file, &baseline('a'), None).unwrap();
    let beside = |name: &str| file.with_file_name(name);
    // Each of these resembles the temporary name.
    let other = beside(".baseline.sqlite.partial-0123456789abcdef");
    publish(&other, &baseline('c'), None).unwrap();
    fs::write(beside(".baseline.sqlite.partial-20261225T140000Z"), "").unwrap();
    fs::write(beside(".baseline.sqlite.partial-backup"), "kept by hand").unwrap();
    fs::write(beside(".other.sqlite.partial"), "of another baseline").unwrap();
    let others = || {
        let mut names = names(file.parent().unwrap());
        names.retain(|name| name != "baseline.sqlite");
        let content = |name: String| (fs::read(beside(&name)).unwrap(), name);
        names.into_iter().map(content).collect::<Vec<_>>()
    };
    let before = others();
    let mut unwritable = baseline('b');
    unwritable.refresh.at = u64::MAX;
    publish(&file, &unwritable, Some(identity)).unwrap_err();
    assert_eq!(others(), before);
    publish(&file, &baseline('b'), Some(identity)).unwrap();
    assert_eq!(others(), before);
}

// @mara verifies REQ-PUBLISH-BASELINE
#[test]
fn publishing_through_a_dangling_link_creates_its_target() {
    let (directory, file) = directory();
    // The second link names its target relative to its own directory.
    let links = [directory.path().join("outer"), directory.path().join("sub")];
    fs::create_dir(&links[1]).unwrap();
    let inner = links[1].join("inner");
    symlink(&inner, &links[0]).unwrap();
    symlink(Path::new("..").join(DEFAULT_PATH), &inner).unwrap();
    assert!(load(&links[0]).unwrap().is_none());

    let identity = publish(&links[0], &baseline('a'), None).unwrap();
    for link in [&links[0], &inner] {
        assert!(fs::symlink_metadata(link).unwrap().is_symlink());
    }
    assert_eq!(load(&file).unwrap().unwrap().identity(), identity);
    // Both names lead to the same lock.
    assert_eq!(
        names(file.parent().unwrap()),
        ["baseline.sqlite", "baseline.sqlite.lock"]
    );
}

// @mara verifies REQ-PUBLISH-BASELINE
#[test]
fn a_link_reached_through_a_new_directory_keeps_its_target() {
    let (directory, _) = directory();
    let root = directory.path();
    fs::create_dir(root.join("existing")).unwrap();
    let inner = root.join("existing/inner");
    symlink("../real/baseline.sqlite", &inner).unwrap();
    // `missing` does not exist yet, so the path stops there until publication creates it.
    let outer = root.join("outer");
    symlink("missing/../existing/inner", &outer).unwrap();

    let identity = publish(&outer, &baseline('a'), None).unwrap();
    for link in [&outer, &inner] {
        assert!(fs::symlink_metadata(link).unwrap().is_symlink());
    }
    let target = root.join("real/baseline.sqlite");
    assert_eq!(load(&target).unwrap().unwrap().identity(), identity);
    assert_eq!(
        names(&root.join("real")),
        ["baseline.sqlite", "baseline.sqlite.lock"]
    );
}

// @mara verifies REQ-PUBLISH-BASELINE
#[test]
fn an_unreachable_baseline_is_not_called_damaged() {
    let (directory, file) = directory();
    let identity = publish(&file, &baseline('a'), None).unwrap();
    // SQLite accepts 512 bytes. Linux accepts 4096.
    let mut deep = directory.path().to_path_buf();
    deep.extend(["d".repeat(200), "d".repeat(200), "d".repeat(200)]);
    fs::create_dir_all(&deep).unwrap();
    let deep = deep.join("baseline.sqlite");
    fs::rename(&file, &deep).unwrap();
    let before = fs::read(&deep).unwrap();
    for error in [
        read_header(&deep).unwrap_err(),
        load(&deep).unwrap_err(),
        publish(&deep, &baseline('b'), Some(identity)).unwrap_err(),
    ] {
        assert!(matches!(error, StoreError::Io { .. }), "{error:?}");
    }
    assert_eq!(fs::read(&deep).unwrap(), before);
}

// @mara verifies REQ-READ-ONLY
// @mara verifies ADR-PUBLISH-RENAME
#[test]
fn a_baseline_with_changes_beside_it_is_refused() {
    let (_directory, file) = directory();
    let original = large('a');
    let identity = publish(&file, &original, None).unwrap();
    let wal = "PRAGMA journal_mode = WAL; PRAGMA user_version = 4;";
    // The small cache makes SQLite change the file before the transaction ends.
    let journal = "PRAGMA cache_size = 1; BEGIN; DELETE FROM input;";
    for (sql, suffix) in [(wal, "-wal"), (journal, "-journal")] {
        let source = TempDir::new().unwrap();
        let source = source.path().join("baseline.sqlite");
        fs::copy(&file, &source).unwrap();
        let writer = Connection::open(&source).unwrap();
        writer.execute_batch(sql).unwrap();

        // The state that a writer leaves when it is killed.
        let left = TempDir::new().unwrap();
        let copy = left.path().join("baseline.sqlite");
        let beside = |path: &Path| path.with_file_name(format!("baseline.sqlite{suffix}"));
        fs::copy(&source, &copy).unwrap();
        fs::copy(beside(&source), beside(&copy)).unwrap();
        drop(writer);
        let state = || (fs::read(&copy).unwrap(), fs::read(beside(&copy)).unwrap());
        let before = (names(left.path()), state());

        let refused = |error: StoreError| {
            let text = error.to_string();
            assert!(text.contains(&format!("baseline.sqlite{suffix}")), "{text}");
        };
        refused(read_header(&copy).unwrap_err());
        refused(load(&copy).unwrap_err());
        assert_eq!((names(left.path()), state()), before);
        refused(publish(&copy, &baseline('b'), Some(identity)).unwrap_err());
        assert_eq!(state(), before.1);

        // SQLite looks beside the target of a link, and so must Ripple.
        let elsewhere = TempDir::new().unwrap();
        let link = elsewhere.path().join("link.sqlite");
        symlink(&copy, &link).unwrap();
        refused(load(&link).unwrap_err());

        // SQLite would apply what is left to whatever file comes next.
        fs::remove_file(&copy).unwrap();
        refused(publish(&copy, &baseline('b'), None).unwrap_err());
        assert!(!copy.exists());
    }

    // A database in WAL mode without such a file holds everything itself.
    let writer = Connection::open(&file).unwrap();
    writer.execute_batch("PRAGMA journal_mode = WAL;").unwrap();
    writer.close().unwrap();
    let before = names(file.parent().unwrap());
    assert_eq!(load(&file).unwrap().unwrap().identity(), identity);
    assert_eq!(read_header(&file).unwrap().unwrap(), original.header());
    assert_eq!(names(file.parent().unwrap()), before);
}

// @mara verifies ADR-BASELINE-VALUE
#[test]
fn a_header_that_contradicts_the_tests_is_damage() {
    assert!(Gaps::new([]).is_none());
    let no_reason = "DELETE FROM gap WHERE test = (SELECT id FROM test WHERE name = 'missing')";
    let edits = [
        (no_reason, true),
        // The identity covers none of these rows, since no test can hold them.
        (
            "INSERT INTO gap SELECT id, 'lost-hits' FROM test WHERE name = 'empty'",
            false,
        ),
        (
            "INSERT INTO file_hit SELECT id, x'6275696c642e7273' FROM test WHERE name = 'missing'",
            false,
        ),
        (
            "INSERT INTO program VALUES (99, 'example', 'io', 'never-ran')",
            false,
        ),
    ];
    for (edit, in_header) in edits {
        let (_directory, file) = directory();
        let identity = publish(&file, &baseline('a'), None).unwrap();
        let changed = Connection::open(&file).unwrap().execute(edit, []).unwrap();
        assert_eq!(changed, 1, "{edit}");
        if in_header {
            let error = read_header(&file).unwrap_err();
            assert!(matches!(error, StoreError::Damaged { .. }), "{error:?}");
        }
        let error = load(&file).unwrap_err();
        assert!(
            matches!(error, StoreError::Damaged { .. }),
            "{edit}: {error:?}"
        );
        refuses_to_replace(&file, identity);
    }
}
