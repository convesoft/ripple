//! Runs `cargo ripple collect --build-dir` on disposable workspaces with the real Cargo, nextest and
//! LLVM tools. The program of the fixture looks for a tool beside itself.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::SystemTime;

use cargo_ripple::baseline::store::{DEFAULT_PATH, load};
use cargo_ripple::baseline::{Baseline, TestCoverage};
use cargo_ripple::build::ArtifactId;
use serde_json::{Value as Json, json};

mod common;
use common::{git, write};
#[path = "common/project.rs"]
mod project;
use project::Project;

const MANIFEST: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";

const LIBRARY: &str = "pub fn first() -> u32 { 1 }\npub fn second() -> u32 { 2 }\n";

const MAIN: &str = r#"fn main() {
    let program = std::env::current_exe().unwrap();
    let tool = program.parent().unwrap().join("../tool-1.0/tool");
    assert!(std::env::var_os("NO_TOOL").is_some() || tool.exists(), "no {}", tool.display());
    if std::env::args().nth(1).is_some() { app::second() } else { app::first() };
}
"#;

const TESTS: &str = r#"use std::process::Command;

#[test]
fn first() {
    assert!(Command::new(env!("CARGO_BIN_EXE_app")).status().unwrap().success());
}

#[test]
fn second() {
    assert!(Command::new(env!("CARGO_BIN_EXE_app")).arg("2").status().unwrap().success());
}
"#;

const TOOL: &str = "tool-1.0/tool";

/// A workspace in `ws`, without build output or a tool.
fn workspace(in_git: bool) -> Project {
    let project = Project::new();
    project.checkout("ws", LIBRARY, in_git);
    project
}

impl Project {
    fn checkout(&self, name: &str, library: &str, in_git: bool) {
        let root = self.base.join(name);
        write(&root, "Cargo.toml", MANIFEST);
        write(&root, "src/lib.rs", library);
        write(&root, "src/main.rs", MAIN);
        write(&root, "tests/cases.rs", TESTS);
        write(&root, ".gitignore", "target/\nCargo.lock\n");
        if in_git {
            git(&root, &["init", "-q"]);
            commit(&root);
        }
    }

    fn root(&self) -> PathBuf {
        self.base.join("ws")
    }

    /// `directory` is relative to the parent of the workspace.
    fn run_in(&self, directory: &str, args: &[&str]) -> (Json, Output) {
        let output = Command::new(env!("CARGO_BIN_EXE_cargo-ripple"))
            .arg("ripple")
            .args([args[0], "--json"])
            .args(&args[1..])
            .current_dir(self.base.join(directory))
            .env_clear()
            .envs(&self.environment)
            .output()
            .unwrap();
        let report = serde_json::from_slice(&output.stdout)
            .unwrap_or_else(|error| panic!("{error}: {output:?}"));
        (report, output)
    }

    fn json(&self, args: &[&str]) -> Json {
        self.run_in("ws", args).0
    }

    /// Collect with success. Returns the report.
    fn collected(&self, args: &[&str]) -> Json {
        let (report, output) = self.run_in("ws", &[&["collect"], args].concat());
        assert_eq!(
            output.status.code(),
            Some(0),
            "{args:?} {report} {output:?}"
        );
        assert_eq!(report["gaps"], json!([]), "{report}");
        report
    }

    fn baseline(&self) -> Baseline {
        load(&self.root().join(DEFAULT_PATH)).unwrap().unwrap()
    }

    /// Everything below the directory of the project, except for the home of Cargo.
    fn files(&self) -> BTreeMap<PathBuf, (SystemTime, Option<Vec<u8>>)> {
        let mut found = BTreeMap::new();
        let mut pending = vec![self.base.clone()];
        while let Some(path) = pending.pop() {
            let metadata = fs::symlink_metadata(&path).unwrap();
            if metadata.is_dir() && !path.ends_with("cargo-home") {
                let entries = fs::read_dir(&path).unwrap();
                pending.extend(entries.map(|entry| entry.unwrap().path()));
            }
            let content = metadata.is_file().then(|| fs::read(&path).unwrap());
            found.insert(path, (metadata.modified().unwrap(), content));
        }
        found
    }
}

fn commit(root: &Path) {
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "--allow-empty", "-m", "change"]);
}

/// The functions of the library that each test ran. Every test must have complete coverage and have
/// started the program.
fn functions(baseline: &Baseline) -> BTreeMap<String, BTreeSet<String>> {
    let tests = baseline.tests.iter().map(|(test, evidence)| {
        let TestCoverage::Complete(hits) = &evidence.coverage else {
            panic!("{test}: {evidence:?}");
        };
        let mut programs = hits.programs.iter();
        assert!(programs.any(|id| matches!(id, ArtifactId::Executable { .. })));
        let items = hits.items.keys();
        let items = items.filter(|item| item.source.as_path() == Path::new("src/lib.rs"));
        let names = items.map(|item| item.qualified_name.clone()).collect();
        (test.name.clone(), names)
    });
    tests.collect()
}

fn ran(tests: &[(&str, &[&str])]) -> BTreeMap<String, BTreeSet<String>> {
    let tests = tests.iter().map(|(test, functions)| {
        let functions = functions.iter().map(|name| (*name).to_owned());
        ((*test).to_owned(), functions.collect())
    });
    tests.collect()
}

fn names(tests: &Json) -> Vec<&str> {
    let tests = tests.as_array().unwrap().iter();
    tests.map(|test| test["test"].as_str().unwrap()).collect()
}

// @mara verifies REQ-BUILD-DIRECTORY
// @mara verifies ADR-BUILD-DIRECTORY
#[test]
fn a_program_finds_the_files_that_the_caller_put_beside_it() {
    let project = workspace(true);
    let root = project.root();
    write(&root, format!("target/{TOOL}"), "");
    let (report, output) = project.run_in("ws", &["run"]);
    assert_eq!(output.status.code(), Some(0), "{report} {output:?}");
    // Without the option, nobody can know the directory in advance.
    let (report, output) = project.run_in("ws", &["collect", "--full"]);
    assert_eq!(report["cause"], "tests-failed", "{output:?}");

    let own = [
        format!("target/coverage/{TOOL}"),
        "target/coverage/debug/addon.so".into(),
    ];
    for file in &own {
        write(&root, file, "of the caller");
    }
    let read = |file: &String| {
        let path = root.join(file);
        (
            fs::metadata(&path).unwrap().modified().unwrap(),
            fs::read(path).unwrap(),
        )
    };
    let before = own.each_ref().map(read);
    let program = root.join("target/coverage/debug/app");
    for (directory, args) in [
        ("ws", ["--full", "--build-dir", "target/coverage"]),
        // A relative path starts from the current directory.
        ("ws/src", ["--full", "--build-dir", "../target/coverage"]),
        ("ws", ["--diff", "--build-dir", "target/coverage"]),
    ] {
        let (report, output) = project.run_in(directory, &[&["collect"], &args[..]].concat());
        assert_eq!(output.status.code(), Some(0), "{report} {output:?}");
        assert_eq!(report["gaps"], json!([]));
        assert!(program.exists());
    }
    assert_eq!(own.each_ref().map(read), before);
    let expected = [("first", &["first"][..]), ("second", &["second"])];
    assert_eq!(functions(&project.baseline()), ran(&expected));
}

/// Nothing is written for any of these, with and without a baseline.
// @mara verifies REQ-BUILD-DIRECTORY
// @mara verifies ADR-BUILD-DIRECTORY
// @mara verifies ADR-COLLECT-REPORT
#[test]
fn a_directory_that_a_build_could_damage_is_refused_before_anything_is_written() {
    let mut project = workspace(false);
    project.environment.insert("NO_TOOL".into(), "1".into());
    let root = project.root();
    symlink("target", root.join("to-target")).unwrap();
    symlink("target/ripple", root.join("to-store")).unwrap();
    symlink("src/lib.rs", root.join("to-file")).unwrap();
    symlink("..", root.join("to-parent")).unwrap();
    let absolute = root.join("target").display().to_string();
    let refused = |args: &[&str], reason: &str, previous: &str| {
        for mode in ["--full", "--diff"] {
            if mode == "--diff" && previous == "absent" {
                continue;
            }
            let before = project.files();
            let (report, output) = project.run_in("ws", &[&["collect", mode], args].concat());
            assert_eq!(report["cause"], "unusable-build-dir", "{args:?} {report}");
            assert_eq!(report["outcome"], "refused");
            assert_eq!(output.status.code(), Some(2));
            let failure = &report["failure"];
            assert_eq!(failure["previous_baseline"], previous);
            let text = failure["reason"].as_str().unwrap();
            assert!(text.contains(reason), "{args:?} {text}");
            let recovery = failure["recovery"].as_str().unwrap();
            assert!(recovery.contains("`--build-dir`"), "{recovery}");
            assert_eq!(project.files(), before, "{args:?}");
        }
    };
    let ordinary = "ordinary builds";
    let store = "belongs to the baseline";
    let sources = "holds sources";
    let file = "is not a directory";
    for previous in ["absent", "intact"] {
        if previous == "intact" {
            project.collected(&["--full"]);
        }
        // An existing baseline is a file on the way.
        let below = if previous == "intact" { file } else { store };
        for (directory, reason) in [
            ("target", ordinary),
            (&*absolute, ordinary),
            ("missing/../target", ordinary),
            ("to-target", ordinary),
            (".", ordinary),
            ("..", ordinary),
            ("to-parent", ordinary),
            ("target/ripple", store),
            ("to-store", store),
            ("target/ripple/missing/..", store),
            ("target/ripple/baseline.sqlite", below),
            ("target/ripple/baseline.sqlite/a", below),
            ("to-store/baseline.sqlite/../a", below),
            ("target/ripple/baseline.sqlite-wal/a", store),
            ("target/ripple/.baseline.sqlite.partial", store),
            ("src/lib.rs", file),
            ("src/lib.rs/a", file),
            ("to-file", file),
        ] {
            refused(&["--build-dir", directory], reason, previous);
        }
    }

    // The settings of the request decide which directories are taken.
    let request = ["--build-dir", "out", "--", "--target-dir", "out/a"];
    refused(&request, ordinary, "intact");
    let request = ["--build-dir", "..", "--", "--target-dir", "/elsewhere"];
    refused(&request, ordinary, "intact");
    let request = ["--build-dir", "out", "--baseline", "out/a.sqlite"];
    refused(&request, store, "absent");
    project.write(
        "ws/.cargo/config.toml",
        "[build]\nbuild-dir = \"between\"\n",
    );
    refused(&["--build-dir", "between"], ordinary, "intact");
    let config = format!(
        "[build]\ntarget-dir = \"{}/elsewhere\"\n",
        project.base.display()
    );
    project.write("ws/.cargo/config.toml", &config);
    refused(&["--build-dir", "."], sources, "intact");
}

/// Cargo compares only the times of the files, so it would take the crates of the first checkout
/// for those of the second, whose files are older.
// @mara verifies REQ-BUILD-DIRECTORY
// @mara verifies ADR-BUILD-DIRECTORY
// @mara verifies REQ-INSTRUMENTATION
#[test]
fn two_checkouts_and_an_ordinary_build_can_use_one_directory_in_turn() {
    let project = Project::new();
    // One function calls the other here.
    let other = "pub fn first() -> u32 { if std::process::id() == 0 { 1 } else { second() } }\n\
                 pub fn second() -> u32 { 2 }\n";
    project.checkout("other", other, false);
    project.checkout("ws", LIBRARY, false);
    write(&project.base, format!("out/{TOOL}"), "");

    let mut ordinary = Command::new(&project.environment[std::ffi::OsStr::new("CARGO")]);
    ordinary
        .args(["test", "--no-run", "--target-dir", "../out"])
        .current_dir(project.root())
        .env_clear()
        .envs(&project.environment);
    assert!(ordinary.output().unwrap().status.success());

    let collect = |checkout: &str| {
        let args = ["collect", "--full", "--build-dir", "../out"];
        let (report, output) = project.run_in(checkout, &args);
        assert_eq!(output.status.code(), Some(0), "{report} {output:?}");
        assert_eq!(report["gaps"], json!([]), "{report}");
        let baseline = project.base.join(checkout).join(DEFAULT_PATH);
        (
            report["result"].clone(),
            functions(&load(&baseline).unwrap().unwrap()),
        )
    };
    let own = ran(&[("first", &["first"]), ("second", &["second"])]);
    let others = ran(&[("first", &["first", "second"]), ("second", &["second"])]);
    for result in ["new-coverage", "unchanged-coverage"] {
        assert_eq!(collect("ws"), (json!(result), own.clone()));
        assert_eq!(collect("other"), (json!(result), others.clone()));
    }
}

/// A selection never names a directory, so a baseline must not depend on it.
// @mara verifies REQ-BUILD-DIRECTORY
// @mara verifies ADR-BUILD-DIRECTORY
#[test]
fn a_baseline_is_reused_whatever_directory_built_it() {
    let project = workspace(true);
    let root = project.root();
    for directory in ["target", "target/ripple/a", "target/b"] {
        write(&root, format!("{directory}/{TOOL}"), "");
    }
    project.collected(&["--full", "--build-dir", "target/ripple/a"]);
    let first = project.baseline();
    assert_eq!(project.json(&["status"])["state"], "usable");
    assert_eq!(project.json(&["select"])["tests"], json!([]));

    // The change selects one test, whatever directory runs it.
    write(&root, "src/lib.rs", &LIBRARY.replace("{ 1 }", "{ 3 }"));
    commit(&root);
    assert_eq!(names(&project.json(&["select"])["tests"]), ["first"]);
    let report = project.json(&["run"]);
    assert_eq!(
        (&report["outcome"], &report["executed"]),
        (&json!("success"), &json!(1))
    );

    // A directory without the tool fails the test and stores nothing.
    for args in [&["--diff"][..], &["--diff", "--build-dir", "target/c"]] {
        let report = project.json(&[&["collect"], args].concat());
        assert_eq!(report["cause"], "tests-failed", "{report}");
        assert_eq!(names(&report["failed"]), ["first"]);
        assert_eq!(project.baseline().identity(), first.identity());
    }
    let report = project.collected(&["--diff", "--build-dir", "target/b"]);
    assert_eq!(
        (&report["ran"], &report["retained"]),
        (&json!(1), &json!(1))
    );
    assert_eq!(
        (&report["reasons"], &report["fallback_paths"]),
        (&json!([]), &json!([]))
    );
    let refreshed = project.baseline();
    assert_eq!(refreshed.context, first.context);
    assert_eq!(functions(&refreshed), functions(&first));

    // The build of the first directory is older than the change.
    let report = project.collected(&["--full", "--build-dir", "target/ripple/a"]);
    assert_eq!(report["result"], "unchanged-coverage", "{report}");
    // Nothing is affected, so the default directory needs no tool.
    assert_eq!(project.collected(&["--diff"])["ran"], 0);
}

// @mara verifies REQ-BUILD-DIRECTORY
// @mara verifies ADR-BUILD-DIRECTORY
// @mara verifies ADR-COLLECTION-INPUTS
#[test]
fn the_files_in_the_chosen_directory_are_no_inputs_of_a_collection() {
    for in_git in [true, false] {
        let mut project = workspace(in_git);
        let root = project.root();
        project.environment.insert("NO_TOOL".into(), "1".into());
        let inputs = || {
            let inputs = project.baseline().inputs.into_keys();
            let inputs = inputs.map(|path| path.as_path().display().to_string());
            inputs.collect::<BTreeSet<_>>()
        };
        let selected = || {
            let report = project.json(&["select"]);
            assert_eq!(report["outcome"], "success", "{report}");
            names(&report["tests"]).len()
        };
        project.collected(&["--full"]);
        let expected = inputs();

        // Ripple marks a directory that it creates, so later commands leave it out too.
        for directory in ["made", "../outside"] {
            for mode in ["--full", "--diff"] {
                project.collected(&[mode, "--build-dir", directory]);
                assert_eq!(inputs(), expected, "in Git: {in_git}, {directory}");
                assert_eq!(selected(), 0);
            }
            assert!(root.join(directory).join("CACHEDIR.TAG").exists());
        }

        // No rule covers this one, so the other commands take its files for new inputs.
        write(&root, format!("own/{TOOL}"), "");
        for mode in ["--full", "--diff"] {
            project.collected(&[mode, "--build-dir", "own"]);
            assert_eq!(inputs(), expected, "in Git: {in_git}");
            assert!(!root.join("own/CACHEDIR.TAG").exists());
        }
        assert_eq!(selected(), 2);
        if in_git {
            let report = project.json(&["collect", "--full"]);
            assert_eq!(report["cause"], "dirty-checkout", "{report}");
            // A file that Git tracks is an input wherever it lies.
            git(&root, &["add", "own/tool-1.0"]);
            git(&root, &["commit", "-qm", "tool"]);
            project.collected(&["--full", "--build-dir", "own"]);
            assert!(inputs().contains(&format!("own/{TOOL}")));
        }
        write(&root, ".gitignore", "target/\nCargo.lock\nown/\n");
        if in_git {
            commit(&root);
        }
        project.collected(&["--full", "--build-dir", "own"]);
        assert_eq!(selected(), 0);
    }
}

// @mara verifies ADR-BUILD-DIRECTORY
#[test]
fn a_directory_that_another_collection_uses_is_refused() {
    let project = workspace(false);
    let root = project.root();
    write(&root, format!("target/coverage/{TOOL}"), "");
    write(&root, "target/coverage/ripple/lock", "");
    let lock = File::open(root.join("target/coverage/ripple/lock")).unwrap();
    lock.lock().unwrap();
    let args = ["collect", "--full", "--build-dir", "target/coverage"];
    let (report, output) = project.run_in("ws", &args);
    assert_eq!(output.status.code(), Some(2), "{report}");
    assert_eq!(report["cause"], "unusable-build-dir");
    let reason = report["failure"]["reason"].as_str().unwrap();
    assert!(reason.contains("another collection"), "{reason}");
    drop(lock);
    project.collected(&args[1..]);
}
