//! Runs `cargo ripple collect --full` on disposable workspaces with the real Cargo, nextest and
//! LLVM tools. The variable `MODE` tells the tests of the fixture how to disturb the collection.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use cargo_ripple::PackageName;
use cargo_ripple::baseline::store::{DEFAULT_PATH, load};
use cargo_ripple::baseline::{Gap, InputName, Revision, TestCoverage, Value};
use cargo_ripple::build::ArtifactId;
use cargo_ripple::nextest::{TestBinaryId, TestId};
use serde_json::{Value as Json, json};

mod common;
use common::{git, write};
#[path = "common/listing.rs"]
mod listing;
use listing::listing;
#[path = "common/project.rs"]
mod project;
use project::Project;

const RIPPLE: &str = env!("CARGO_BIN_EXE_cargo-ripple");

const MANIFEST: &str = r#"[package]
name = "app"
version = "0.1.0"
edition = "2024"

[features]
extra = []

[package.metadata.ripple]
version = 1
environment = ["DECLARED"]
"#;

const TESTS: &str = r##"use std::os::unix::process::{CommandExt, parent_id};
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

fn mode() -> String {
    std::env::var("MODE").unwrap_or_default()
}

fn scratch(name: &str) -> PathBuf {
    PathBuf::from(std::env::var_os("SCRATCH").unwrap()).join(name)
}

/// Leave no profile, but pass.
fn vanish() {
    panic!("{}", Command::new("true").exec());
}

fn kill(signal: &str, pid: u32) {
    assert!(Command::new("kill").args([signal, &pid.to_string()]).status().unwrap().success());
}

/// The parent of nextest is Ripple, since Cargo replaces itself with nextest.
fn ripple() -> u32 {
    let stat = std::fs::read_to_string(format!("/proc/{}/stat", parent_id())).unwrap();
    let (_, fields) = stat.rsplit_once(')').unwrap();
    fields.split_whitespace().nth(1).unwrap().parse().unwrap()
}

/// Nextest must end this test, since the signal went to Ripple alone.
fn stop_ripple(signal: &str) {
    std::fs::write(scratch("pid"), std::process::id().to_string()).unwrap();
    kill(signal, ripple());
    std::thread::sleep(Duration::from_secs(20));
    std::fs::write(scratch("survived"), "").unwrap();
}

#[test]
fn library() {
    println!("output of a test");
    assert_eq!(app::shared(), 1);
    if mode() == "no coverage" {
        vanish();
    }
}

#[test]
fn child() {
    if mode() == "no coverage" {
        vanish();
    }
    assert!(Command::new(env!("CARGO_BIN_EXE_app")).status().unwrap().success());
}

#[test]
fn disturbed() {
    let profile = PathBuf::from(std::env::var_os("LLVM_PROFILE_FILE").unwrap());
    let baseline = scratch("store/baseline.sqlite");
    match &*mode() {
        "" => {}
        "corrupt" => std::fs::write(profile.with_file_name("added.profraw"), "garbled").unwrap(),
        "lost" | "no coverage" => vanish(),
        "failure" => panic!("the test fails"),
        "no record" => {
            std::fs::remove_file(profile.parent().unwrap().with_extension("json")).unwrap();
        }
        "no report" => kill("-KILL", parent_id()),
        "edit" => std::fs::write("notes.txt", "changed").unwrap(),
        "replace" => std::fs::rename(scratch("other.sqlite"), baseline).unwrap(),
        "remove" => std::fs::remove_file(baseline).unwrap(),
        "SIGTERM" => stop_ripple("-TERM"),
        "SIGINT" => stop_ripple("-INT"),
        other => panic!("{other}"),
    }
}

#[test]
#[ignore]
fn ignored() {}

#[cfg(feature = "extra")]
#[test]
fn extra() {}
"##;

/// A small workspace without Git, ignore rules, lockfile, or build output.
fn workspace() -> Project {
    let project = Project::new();
    project.write("ws/Cargo.toml", MANIFEST);
    project.write("ws/src/lib.rs", "pub fn shared() -> u32 { 1 }\n");
    project.write("ws/src/main.rs", "fn main() { app::shared(); }\n");
    project.write("ws/tests/cases.rs", TESTS);
    project.write("ws/notes.txt", "original");
    project
}

/// The same in a clean Git checkout.
fn checkout() -> Project {
    let project = workspace();
    project.write("ws/.gitignore", "target/\n");
    let root = project.base.join("ws");
    git(&root, &["init", "-q"]);
    commit(&root);
    project
}

fn commit(root: &Path) -> Revision {
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "--allow-empty", "-m", "change"]);
    Revision::new(&git(root, &["rev-parse", "HEAD"])).unwrap()
}

impl Project {
    fn root(&self) -> PathBuf {
        self.base.join("ws")
    }

    fn store(&self) -> PathBuf {
        self.base.join("store")
    }

    fn set(&mut self, name: &str, value: &str) {
        self.environment.insert(name.into(), value.into());
    }

    fn run(&self, root: &Path, args: &[&str]) -> Output {
        Command::new(RIPPLE)
            .args(args)
            .current_dir(root)
            .env_clear()
            .envs(&self.environment)
            .output()
            .unwrap()
    }

    fn collect_with(&self, args: &[&str]) -> (Json, Output) {
        let args = [&["ripple", "collect", "--full", "--json"], args].concat();
        let output = self.run(&self.root(), &args);
        let report: Json = serde_json::from_slice(&output.stdout)
            .unwrap_or_else(|error| panic!("{error}: {output:?}"));
        assert_eq!(report["report"], "collect");
        assert_eq!(report["version"], 1);
        // Whatever happened, nothing private stays behind.
        let private = fs::read_dir(self.root().join("target/ripple"));
        for entry in private.into_iter().flatten() {
            let name = entry.unwrap().file_name();
            assert!(!name.to_string_lossy().starts_with("collect-"), "{name:?}");
        }
        (report, output)
    }

    /// Collect into a directory of its own outside the workspace.
    fn collect(&self) -> (Json, Output) {
        self.collect_with(&["--baseline", "../store/baseline.sqlite"])
    }

    fn collected(&self) -> Json {
        let (report, output) = self.collect();
        assert_eq!(output.status.code(), Some(0), "{report} {output:?}");
        assert_eq!(report["outcome"], "success");
        report
    }

    fn status(&self, root: &Path, args: &[&str]) -> Json {
        let output = self.run(root, &[&["ripple", "status", "--json"], args].concat());
        serde_json::from_slice(&output.stdout).unwrap()
    }

    /// Collect in this mode, with and without a previous baseline, and return the second report.
    /// Neither may change the directory of the baseline.
    fn refused(&mut self, mode: &str, cause: &str) -> Json {
        self.set("MODE", mode);
        let aside = self.base.join("aside");
        fs::rename(self.store(), &aside).unwrap();
        self.stopped(cause, "absent");
        assert!(!self.store().exists());
        fs::rename(aside, self.store()).unwrap();

        let before = listing(&self.store());
        assert!(!before.is_empty());
        let report = self.stopped(cause, "intact");
        assert_eq!(before, listing(&self.store()));
        report
    }

    /// The outcome, the exit status, and the cause must agree with the contract.
    fn stopped(&self, cause: &str, previous: &str) -> Json {
        let (report, output) = self.collect();
        let (outcome, status) = match cause {
            "tests-failed" => ("tests-failed", 3),
            "dirty-checkout"
            | "missing-results"
            | "changed-inputs"
            | "no-usable-coverage"
            | "replaced-baseline"
            | "unreadable-baseline" => ("refused", 2),
            _ => ("error", 1),
        };
        assert_eq!(report["cause"], cause, "{report}");
        assert_eq!(report["result"], "not-stored");
        assert_eq!(report["outcome"], outcome);
        assert_eq!(output.status.code(), Some(status));
        assert_eq!(report["failure"]["previous_baseline"], previous);
        report
    }
}

fn test(name: &str) -> TestId {
    TestId {
        binary: TestBinaryId {
            package: PackageName("app".into()),
            nextest_id: "app::cases".into(),
        },
        name: name.into(),
    }
}

fn named(name: &str) -> Json {
    json!({ "package": "app", "binary": "app::cases", "test": name })
}

fn assert_failure(report: &Json, reason: &str, recovery: &str) {
    for (field, expected) in [("reason", reason), ("recovery", recovery)] {
        let text = report["failure"][field].as_str().unwrap();
        assert!(text.contains(expected), "{field}: {text}");
    }
}

// @mara verifies REQ-FULL-COLLECTION
// @mara verifies REQ-PUBLISH-BASELINE
// @mara verifies REQ-REFRESH-OUTCOME
// @mara verifies ADR-COLLECTION-INPUTS
// @mara verifies ADR-COLLECT-REPORT
#[test]
fn a_full_collection_stores_every_eligible_test_with_its_inputs() {
    for in_git in [true, false] {
        let mut project = if in_git { checkout() } else { workspace() };
        project.set("DECLARED", "a value");
        let head = in_git.then(|| commit(&project.root()));
        let (report, output) = project.collect_with(&[]);
        assert_eq!(output.status.code(), Some(0), "{output:?}");

        let file = project.root().join(DEFAULT_PATH);
        assert_eq!(report["outcome"], "success");
        assert_eq!(report["baseline"], json!(file));
        assert_eq!(report["result"], "new-coverage");
        assert_eq!(report["tests"], 3);
        assert_eq!(
            (&report["gaps"], &report["losses"]),
            (&json!([]), &json!([]))
        );

        let baseline = load(&file).unwrap().unwrap();
        assert_eq!(report["identity"], baseline.identity().to_string());
        assert_eq!(baseline.path_base, Path::new(""));
        assert_eq!(baseline.refresh.revision, head);
        assert_eq!(report["refresh"]["at"], baseline.refresh.at);
        let head = head.as_ref().map(Revision::as_str);
        assert_eq!(report["current_revision"], json!(head));

        // The build wrote the lockfile. Build output is no input, even without an ignore rule.
        let mut inputs = BTreeSet::from([
            "Cargo.lock",
            "Cargo.toml",
            "notes.txt",
            "src/lib.rs",
            "src/main.rs",
            "tests/cases.rs",
        ]);
        inputs.extend(in_git.then_some(".gitignore"));
        let stored = baseline.inputs.keys().map(|path| path.as_path());
        assert!(
            stored.eq(inputs.iter().map(Path::new)),
            "{:?}",
            baseline.inputs.keys()
        );

        let names: Vec<_> = baseline.tests.keys().cloned().collect();
        assert_eq!(names, ["child", "disturbed", "library"].map(test));
        let mut hits = BTreeMap::new();
        for (test, evidence) in &baseline.tests {
            assert_eq!(evidence.origin, baseline.refresh.revision);
            let TestCoverage::Complete(found) = &evidence.coverage else {
                panic!("{evidence:?}");
            };
            assert!(found.items.values().all(|hashes| hashes.len() == 1));
            let items = found.items.keys();
            let items = items.map(|item| {
                (
                    item.source.as_path().to_str().unwrap(),
                    &*item.qualified_name,
                )
            });
            hits.insert(&*test.name, (items.collect::<Vec<_>>(), &found.programs));
        }
        let program = ArtifactId::Executable {
            package: PackageName("app".into()),
            target: "app".into(),
        };
        let own = ArtifactId::Test(test("").binary);
        let (items, programs) = &hits["child"];
        assert!(items.contains(&("src/main.rs", "main")), "{items:?}");
        assert!(items.contains(&("src/lib.rs", "shared")));
        assert_eq!(**programs, BTreeSet::from([own.clone(), program]));
        let (items, programs) = &hits["library"];
        assert!(items.contains(&("src/lib.rs", "shared")));
        assert!(!items.contains(&("src/main.rs", "main")));
        assert_eq!(**programs, BTreeSet::from([own]));

        let context = &baseline.context.0;
        let declared = InputName::Environment("DECLARED".into());
        assert_eq!(context[&declared], Value::digest_of("a value"));
        assert!(matches!(context[&InputName::Lockfile], Value::Digest(_)));
        assert_eq!(project.status(&project.root(), &[])["state"], "usable");
    }
}

/// The first collection in a fresh checkout creates the lockfile, which is an input.
// @mara verifies REQ-CONTEXT
// @mara verifies REQ-STATUS
// @mara verifies REQ-PATH-BASE
// @mara verifies REQ-FULL-COLLECTION
// @mara verifies REQ-REFRESH-OUTCOME
// @mara verifies ADR-COLLECTION-INPUTS
#[test]
fn a_collected_baseline_is_usable_here_and_in_an_equal_checkout() {
    let mut project = checkout();
    let root = project.root();
    project.set("DECLARED", "one");
    assert!(!root.join("Cargo.lock").exists());
    let (collected, output) = project.collect_with(&[]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let status = project.status(&root, &[]);
    assert_eq!(status["state"], "usable", "{status}");
    for field in ["identity", "context", "origins", "programs"] {
        assert_eq!(status[field], collected[field]);
    }

    project.set("DECLARED", "two");
    let changed = project.status(&root, &[]);
    assert_eq!(changed["state"], "incompatible");
    let reasons = changed["reasons"].as_array().unwrap();
    assert_eq!(reasons.len(), 1);
    assert_eq!(reasons[0]["input"], "env:DECLARED");
    project.set("DECLARED", "one");

    let other = project.base.join("another place/ws");
    fs::create_dir_all(&other).unwrap();
    let source = root.to_str().unwrap();
    git(&other, &["clone", "-q", source, "."]);
    fs::copy(root.join("Cargo.lock"), other.join("Cargo.lock")).unwrap();
    let copy = other.join(DEFAULT_PATH);
    fs::create_dir_all(copy.parent().unwrap()).unwrap();
    fs::copy(root.join(DEFAULT_PATH), &copy).unwrap();
    let there = project.status(&other, &[]);
    assert_eq!(there["state"], "usable", "{there}");
    assert_eq!(there["identity"], collected["identity"]);
    assert_eq!(there["baseline"], json!(copy));

    // The commit lacks the new lockfile, so the next collection asks for it.
    let (refused, _) = project.collect_with(&[]);
    assert_eq!(refused["cause"], "dirty-checkout");
    assert_eq!(refused["paths"], json!(["Cargo.lock"]));
    let head = commit(&root);
    let (again, _) = project.collect_with(&[]);
    assert_eq!(again["result"], "unchanged-coverage", "{again}");
    assert_eq!(again["refresh"]["commit"]["revision"], head.as_str());
    assert_ne!(again["identity"], collected["identity"]);
}

// @mara verifies REQ-FULL-COLLECTION
// @mara verifies REQ-REFRESH-OUTCOME
// @mara verifies REQ-JSON
#[test]
fn the_nextest_arguments_choose_the_suite() {
    let project = workspace();
    let baseline = project.store().join("baseline.sqlite");
    let args = |nextest: &[&'static str]| {
        [&["--baseline", "../store/baseline.sqlite", "--"], nextest].concat()
    };
    // The test prints to the standard output of nextest.
    let suite = args(&[
        "--features=extra",
        "--cargo-profile",
        "release",
        "--test",
        "cases",
        "--build-jobs=2",
        "--offline",
        "--no-capture",
        "--retries",
        "1",
        "-E",
        "not test(=child)",
        "--run-ignored=all",
    ]);
    let (report, output) = project.collect_with(&suite);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stderr).contains("output of a test"));
    let tests = load(&baseline).unwrap().unwrap().tests;
    let names: Vec<_> = tests.keys().map(|test| &*test.name).collect();
    assert_eq!(names, ["disturbed", "extra", "ignored", "library"]);
    let status = project.status(&project.root(), &suite);
    assert_eq!(status["state"], "usable", "{status}");
    assert_eq!(status["identity"], report["identity"]);

    // An empty plan succeeds.
    let (report, output) = project.collect_with(&args(&["-E", "none()"]));
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(report["tests"], 0);

    let before = listing(&project.store());
    for option in ["--no-run", "--archive-file=a", "--rerun=latest"] {
        let (report, output) = project.collect_with(&args(&[option]));
        assert_eq!(output.status.code(), Some(1));
        assert_eq!(report["cause"], "setup-failed");
        assert_failure(&report, option.split('=').next().unwrap(), "option");
    }
    assert_eq!(before, listing(&project.store()));
}

// @mara verifies REQ-JSON
#[test]
fn a_collection_needs_the_full_option() {
    let project = workspace();
    let output = project.run(&project.root(), &["ripple", "collect", "--json"]);
    assert_eq!(output.status.code(), Some(1));
    let report: Json = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["outcome"], "invalid-request");
    assert_failure(&report, "--full", "--help");
    assert!(!project.root().join("target").exists());
}

// @mara verifies REQ-PROFILE-RECOVERY
// @mara verifies REQ-COLLECTION-RESULTS
// @mara verifies REQ-REFRESH-OUTCOME
#[test]
fn one_lost_profile_is_stored_as_a_gap_beside_complete_coverage() {
    let mut project = workspace();
    project.collected();
    let baseline = project.store().join("baseline.sqlite");
    for (mode, gap, code) in [
        ("corrupt", Gap::LostHits, "lost-hits"),
        ("lost", Gap::NoProfile, "no-profile"),
    ] {
        project.set("MODE", mode);
        let report = project.collected();
        assert_eq!(report["result"], "new-coverage");
        let mut expected = named("disturbed");
        expected["gaps"] = json!([code]);
        assert_eq!(report["gaps"], json!([expected]));
        let losses = report["losses"].as_array().unwrap();
        assert_eq!(losses.len(), 1);
        assert_eq!(
            (&losses[0]["test"], &losses[0]["attempt"]),
            (&json!("disturbed"), &json!(1))
        );

        for (test, evidence) in load(&baseline).unwrap().unwrap().tests {
            let gaps = match (&*test.name, evidence.coverage) {
                ("disturbed", TestCoverage::Incomplete { gaps, .. }) if mode == "corrupt" => gaps,
                ("disturbed", TestCoverage::Missing { gaps }) if mode == "lost" => gaps,
                (name, TestCoverage::Complete(_)) if name != "disturbed" => continue,
                other => panic!("{other:?}"),
            };
            assert_eq!(gaps.as_set(), &BTreeSet::from([gap]));
        }
        // The same gaps again are no new coverage.
        assert_eq!(project.collected()["result"], "unchanged-coverage");
    }
}

// @mara verifies REQ-PUBLISH-BASELINE
// @mara verifies REQ-COLLECTION-RESULTS
// @mara verifies REQ-EXIT-STATUS
// @mara verifies ADR-COLLECT-REPORT
// @mara verifies ADR-COLLECTION-INPUTS
#[test]
fn a_disturbed_run_leaves_the_previous_baseline_untouched() {
    let mut project = workspace();
    project.collected();

    let report = project.refused("no coverage", "no-usable-coverage");
    assert_failure(&report, "no test left usable coverage", "LLVM_PROFILE_FILE");

    let report = project.refused("failure", "tests-failed");
    assert_eq!(report["failed"], json!([named("disturbed")]));
    assert_failure(&report, "app::cases disturbed", "Make the tests pass");

    let report = project.refused("no record", "missing-results");
    assert_eq!(report["unaccounted"], json!([named("disturbed")]));
    assert_failure(&report, "app::cases disturbed", "collect again");

    let report = project.refused("no report", "run-failed");
    assert_failure(&report, "reported no test results", "collect again");

    project.write("ws/notes.txt", "original");
    project.set("MODE", "edit");
    let before = listing(&project.store());
    let report = project.stopped("changed-inputs", "intact");
    assert_eq!(before, listing(&project.store()));
    assert_eq!(report["paths"], json!(["notes.txt"]));
    assert_failure(&report, "notes.txt", "Collect again");

    // Nothing above depends on a leftover. The next collection succeeds.
    project.write("ws/notes.txt", "original");
    project.set("MODE", "");
    assert_eq!(project.collected()["result"], "unchanged-coverage");
}

// @mara verifies REQ-PUBLISH-BASELINE
// @mara verifies ADR-COLLECT-REPORT
#[test]
fn a_failed_build_leaves_the_previous_baseline_untouched() {
    let mut project = workspace();
    project.collected();
    project.write("ws/src/lib.rs", "pub fn shared() -> u32 { \"one\" }\n");
    let report = project.refused("", "build-failed");
    assert_failure(
        &report,
        "instrumented build failed",
        "errors that Cargo printed",
    );

    project.write("ws/Cargo.toml", "[package");
    let output = project.run(&project.root(), &["collect", "--full", "--json"]);
    let report: Json = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        (output.status.code(), &report["outcome"]),
        (Some(1), &json!("error"))
    );
    assert_failure(&report, "Cargo.toml", "manifest");
}

// @mara verifies REQ-FULL-COLLECTION
// @mara verifies REQ-PUBLISH-BASELINE
#[test]
fn a_dirty_checkout_is_refused_before_the_build() {
    let mut project = checkout();
    // Ignored files and a build do not make a checkout dirty.
    let library = project.base.join("library");
    write(&library, "data", "1");
    git(&library, &["init", "-q"]);
    commit(&library);
    let root = project.root();
    git(
        &root,
        &[
            "submodule",
            "--quiet",
            "add",
            library.to_str().unwrap(),
            "vendor",
        ],
    );
    let mut cargo = Command::new("cargo");
    cargo.args(["generate-lockfile", "--offline"]);
    cargo
        .current_dir(&root)
        .env_clear()
        .envs(&project.environment);
    assert!(cargo.status().unwrap().success());
    commit(&root);
    project.collected();

    fs::remove_dir_all(root.join("target")).unwrap();
    // Each edit keeps to one path. The second value undoes it.
    let edits: [(&str, &str, Option<&str>); 4] = [
        ("notes.txt", "edited", Some("original")),
        ("new.txt", "untracked", None),
        ("vendor/data", "2", Some("1")),
        ("vendor/new", "untracked", None),
    ];
    for (path, content, original) in edits {
        project.write(&format!("ws/{path}"), content);
        let report = project.refused("", "dirty-checkout");
        let named = if path == "vendor/data" {
            "vendor"
        } else {
            path
        };
        assert_eq!(report["paths"], json!([named]));
        assert_failure(&report, named, "Commit, ignore, or remove");
        assert!(!root.join("target").exists(), "it built before the refusal");
        match original {
            Some(original) => project.write(&format!("ws/{path}"), original),
            None => fs::remove_file(root.join(path)).unwrap(),
        }
    }
    git(&root, &["mv", "notes.txt", "moved.txt"]);
    let report = project.refused("", "dirty-checkout");
    assert_eq!(report["paths"], json!(["moved.txt", "notes.txt"]));
    git(&root, &["reset", "-q", "--hard"]);
    assert_eq!(project.collected()["result"], "unchanged-coverage");
}

// @mara verifies REQ-PUBLISH-BASELINE
// @mara verifies ADR-EVIDENCE-IDENTITY
// @mara verifies ADR-COLLECT-REPORT
#[test]
fn a_baseline_that_changed_during_the_run_is_kept() {
    let mut project = workspace();
    let file = project.store().join("baseline.sqlite");
    project.set("MODE", "corrupt");
    project.collected();
    let other = fs::read(&file).unwrap();
    fs::write(project.base.join("other.sqlite"), &other).unwrap();
    project.set("MODE", "");
    project.collected();
    assert_ne!(fs::read(&file).unwrap(), other);

    let names = |project: &Project| -> Vec<_> {
        let entries = listing(&project.store()).into_iter();
        entries.map(|(path, ..)| path).collect()
    };
    let before = names(&project);
    project.set("MODE", "replace");
    let report = project.stopped("replaced-baseline", "intact");
    assert_failure(&report, "changed during the collection", "Collect again");
    assert_eq!(fs::read(&file).unwrap(), other);
    assert_eq!(names(&project), before);

    project.set("MODE", "remove");
    project.stopped("replaced-baseline", "absent");
    assert!(!file.exists());

    // Another program's file is refused before the build.
    project.write("store/baseline.sqlite", "the notes of someone else");
    fs::remove_dir_all(project.root().join("target")).unwrap();
    let before = listing(&project.store());
    let report = project.stopped("unreadable-baseline", "unverified");
    assert_failure(&report, "not a Ripple baseline", "Move it away");
    assert_eq!(before, listing(&project.store()));
    assert!(!project.root().join("target").exists());
}

/// The signal goes to Ripple alone, while a test runs.
// @mara verifies REQ-PUBLISH-BASELINE
// @mara verifies ADR-INTERRUPTION
#[test]
fn an_interrupted_collection_stops_its_tests_and_cleans_up() {
    let mut project = workspace();
    project.collected();
    for signal in ["SIGTERM", "SIGINT"] {
        let report = project.refused(signal, "interrupted");
        assert_failure(&report, signal, "Collect again");
        let survived = project.base.join("survived");
        assert!(!survived.exists(), "nothing stopped the test");
        let pid = fs::read_to_string(project.base.join("pid")).unwrap();
        assert!(
            !Path::new("/proc").join(pid).exists(),
            "the test still runs"
        );
    }
    project.set("MODE", "");
    assert_eq!(project.collected()["result"], "unchanged-coverage");
}
