//! Runs `cargo ripple collect --diff` after real collections of a workspace with two crates. Each
//! test of the fixture writes its name into a log, so the log and not the report shows what ran.
//! The variable `MODE` tells the fixture how to disturb a collection.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt as _;
use std::path::PathBuf;
use std::process::{Command, Output};

use cargo_ripple::baseline::store::{load, publish};
use cargo_ripple::baseline::{Baseline, Gap, Gaps, TestCoverage, TestEvidence};
use rusqlite::Connection;
use serde_json::{Value as Json, json};

mod common;
use common::{git, write};
#[path = "common/project.rs"]
mod project;
use project::Project;

const RIPPLE: &str = env!("CARGO_BIN_EXE_cargo-ripple");

const MANIFEST: &str = r#"[workspace]
members = ["crates/*"]
resolver = "3"

[workspace.metadata.ripple]
version = 1
environment = ["DECLARED"]

[[workspace.metadata.ripple.rule]]
paths = ["schemas/**"]
filterset = "binary(cli) & test(reads)"
"#;

const CONFIG: &str = "[profile.ci]\ndefault-filter = \"not binary(perf)\"\n";
const STORE: &str = "pub fn read() -> u8 { 1 }\npub fn write() -> u8 { 2 }\n";
const LIBRARY: &str = "crates/store/src/lib.rs";
const DATA: &str = "crates/store/tests/data.rs";

const MAIN: &str = "\
fn main() {
    let value = if std::env::args().nth(1).is_some() { store::write() } else { store::read() };
    println!(\"{value}\");
}
";

/// Starts each file of tests.
const LOG: &str = r#"
fn ran(name: &str) {
    use std::io::Write as _;
    let log = std::path::Path::new(&std::env::var("SCRATCH").unwrap()).join("ran");
    let mut log = std::fs::File::options().create(true).append(true).open(log).unwrap();
    log.write_all(format!("{name}\n").as_bytes()).unwrap();
    if std::env::var("MODE").as_deref() == Ok("lose all") { vanish(); }
}
/// Leave no profile, but pass.
fn vanish() {
    use std::os::unix::process::CommandExt as _;
    panic!("{}", std::process::Command::new("true").exec());
}
"#;

const DATA_TESTS: &str = r#"
#[test] fn reads() {
    ran("store::data reads");
    assert!(store::read() > 0);
    match std::env::var("MODE").as_deref() {
        Ok("lose") => vanish(),
        Ok("fail") => panic!("the test fails"),
        Ok("edit") => std::fs::write("../../notes.txt", "edited").unwrap(),
        Ok("no record") => {
            let profile = std::path::PathBuf::from(std::env::var_os("LLVM_PROFILE_FILE").unwrap());
            std::fs::remove_file(profile.parent().unwrap().with_extension("json")).unwrap();
        }
        _ => {}
    }
}
"#;

const OTHER_TESTS: &str = r#"
#[test] fn reads() { ran("store::other reads"); assert!(store::read() > 0); }
#[test] fn writes() { ran("store::other writes"); assert!(store::write() > 0); }
"#;

/// Has a case with the name of one in each other binary.
const PERF_TESTS: &str = r#"
#[test] fn reads() { ran("store::perf reads"); assert!(store::read() > 0); }
"#;

const CLI_TESTS: &str = r#"
fn run(arguments: &[&str]) {
    let status = std::process::Command::new(env!("CARGO_BIN_EXE_app")).args(arguments).status();
    assert!(status.unwrap().success());
}
#[test] fn reads() { ran("app::cli reads"); run(&[]); }
#[test] fn writes() { ran("app::cli writes"); run(&["write"]); }
"#;

const EVERY: [&str; 6] = [
    "app::cli reads",
    "app::cli writes",
    "store::data reads",
    "store::other reads",
    "store::other writes",
    "store::perf reads",
];
/// They run `store::read`.
const READERS: [&str; 4] = [
    "app::cli reads",
    "store::data reads",
    "store::other reads",
    "store::perf reads",
];

type Evidence = BTreeMap<String, TestEvidence>;

/// A workspace without a baseline, with or without Git.
fn workspace(in_git: bool) -> Project {
    let project = Project::new();
    let root = project.root();
    write(&root, "Cargo.toml", MANIFEST);
    for (package, dependencies) in [("store", ""), ("app", "store = { path = \"../store\" }")] {
        let manifest = format!(
            "[package]\nname = \"{package}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
             [dependencies]\n{dependencies}\n"
        );
        write(&root, format!("crates/{package}/Cargo.toml"), &manifest);
    }
    write(&root, LIBRARY, STORE);
    write(&root, "crates/app/src/main.rs", MAIN);
    for (path, tests) in [
        (DATA, DATA_TESTS),
        ("crates/store/tests/other.rs", OTHER_TESTS),
        ("crates/store/tests/perf.rs", PERF_TESTS),
        ("crates/app/tests/cli.rs", CLI_TESTS),
    ] {
        write(&root, path, &format!("{LOG}{tests}"));
    }
    write(&root, "schemas/table.json", "{}");
    write(&root, "notes.txt", "1");
    write(&root, ".gitignore", "target/\nCargo.lock\n");
    write(&root, ".config/nextest.toml", CONFIG);
    if in_git {
        git(&root, &["init", "-q"]);
    }
    project.commit();
    project
}

/// The same with a baseline for these options of nextest.
fn collected(in_git: bool, suite: &[&str]) -> Project {
    let project = workspace(in_git);
    let output = project.run(&[&["collect", "--full", "--json", "--"], suite].concat());
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    project.ran();
    project
}

impl Project {
    fn root(&self) -> PathBuf {
        self.base.join("ws")
    }

    fn file(&self) -> PathBuf {
        self.root().join("target/ripple/baseline.sqlite")
    }

    fn mode(&mut self, mode: &str) {
        self.environment.insert("MODE".into(), mode.into());
    }

    /// Commit everything if there is a repository. Returns its new revision.
    fn commit(&self) -> Option<String> {
        let root = self.root();
        root.join(".git").exists().then(|| {
            git(&root, &["add", "."]);
            git(&root, &["commit", "-q", "--allow-empty", "-m", "change"]);
            git(&root, &["rev-parse", "HEAD"])
        })
    }

    fn edit(&self, path: &str, before: &str, after: &str) -> Option<String> {
        let path = self.root().join(path);
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains(before), "{text}");
        fs::write(path, text.replacen(before, after, 1)).unwrap();
        self.commit()
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(RIPPLE)
            .arg("ripple")
            .args(args)
            .current_dir(self.root())
            .env_clear()
            .envs(&self.environment)
            .output()
            .unwrap()
    }

    fn json(&self, args: &[&str]) -> Json {
        let output = self.run(args);
        serde_json::from_slice(&output.stdout).unwrap_or_else(|error| panic!("{error}: {output:?}"))
    }

    /// The tests that ran since the last call, in order of their names.
    fn ran(&self) -> Vec<String> {
        let log = self.base.join("ran");
        let text = fs::read_to_string(&log).unwrap_or_default();
        let _ = fs::remove_file(log);
        let mut names: Vec<_> = text.lines().map(str::to_owned).collect();
        names.sort();
        names
    }

    fn load(&self) -> Baseline {
        load(&self.file()).unwrap().unwrap()
    }

    fn evidence(&self) -> Evidence {
        let tests = self.load().tests.into_iter();
        tests
            .map(|(test, evidence)| (test.to_string(), evidence))
            .collect()
    }

    /// The names that `select` reports.
    fn selected(&self) -> Vec<String> {
        let report = self.json(&["select", "--json"]);
        assert_eq!(report["selection"], "tests", "{report}");
        names(&report["tests"])
    }

    fn diff(&self, suite: &[&str]) -> (Json, Output) {
        let output = self.run(&[&["collect", "--diff", "--json", "--"], suite].concat());
        let report: Json = serde_json::from_slice(&output.stdout)
            .unwrap_or_else(|error| panic!("{error}: {output:?}"));
        assert_eq!(report["report"], "collect");
        assert_eq!(report["version"], 1);
        (report, output)
    }

    /// Refresh, and check that exactly `expected` ran and that every other stored test kept its
    /// evidence. Returns the report.
    fn refreshed(&self, suite: &[&str], expected: &[&str], removed: &[&str]) -> Json {
        let before = self.evidence();
        let (report, output) = self.diff(suite);
        assert_eq!(output.status.code(), Some(0), "{report} {output:?}");
        assert_eq!(report["outcome"], "success");
        assert_eq!(self.ran(), expected, "{report}");
        assert_eq!(report["ran"], expected.len());
        assert_eq!(names(&report["removed"]), removed);
        for list in ["losses", "gaps", "fallback_paths", "reasons"] {
            assert!(report[list].is_array(), "{list}: {report}");
        }

        let baseline = self.load();
        let after = self.evidence();
        let mut kept = 0;
        for (test, evidence) in &before {
            if removed.contains(&&**test) {
                assert!(!after.contains_key(test), "{test}");
            } else if !expected.contains(&&**test) {
                assert_eq!(after.get(test), Some(evidence), "{test}");
                kept += 1;
            }
        }
        for test in expected {
            assert_eq!(after[*test].origin, baseline.refresh.revision, "{test}");
        }
        assert_eq!(report["retained"], kept);
        assert_eq!(report["tests"], after.len());
        assert_eq!(after.len(), kept + expected.len());
        assert_eq!(report["identity"], baseline.identity().to_string());

        // The new comparison point is the current state.
        let status = self.json(&[&["status", "--json", "--"], suite].concat());
        assert_eq!(status["state"], "usable", "{status}");
        assert_eq!(status["identity"], report["identity"]);
        let commit = &report["refresh"]["commit"];
        match self.root().join(".git").exists() {
            true => assert_eq!(
                commit["revision"],
                git(&self.root(), &["rev-parse", "HEAD"])
            ),
            false => assert!(commit.is_null(), "{report}"),
        }
        report
    }

    /// Refresh in vain. The file of the baseline keeps every byte.
    fn refused(&self, suite: &[&str], cause: &str) -> Json {
        let bytes = fs::read(self.file()).ok();
        let (report, output) = self.diff(suite);
        assert_eq!(report["cause"], cause, "{report} {output:?}");
        assert_eq!(report["result"], "not-stored");
        let (outcome, status) = match cause {
            "tests-failed" => ("tests-failed", 3),
            "build-failed" | "discovery-failed" => ("error", 1),
            _ => ("refused", 2),
        };
        assert_eq!(report["outcome"], outcome);
        assert_eq!(output.status.code(), Some(status));
        assert_eq!(fs::read(self.file()).ok(), bytes);
        for list in ["hidden", "fallback_paths", "reasons", "missing", "failed"] {
            assert!(report[list].is_array(), "{list}: {report}");
        }
        let hides = !report["hidden"].as_array().unwrap().is_empty();
        assert_eq!(hides, cause == "hidden-tests", "{report}");
        report
    }

    /// Put a program in front of Cargo that runs this script first.
    fn wrap_cargo(&mut self, script: &str) {
        let cargo = self.base.join("bin/cargo");
        let text = format!("#!/bin/sh\n{script}\nPATH=\"$REAL_PATH\" exec cargo \"$@\"\n");
        self.write("bin/cargo", &text);
        fs::set_permissions(&cargo, Permissions::from_mode(0o755)).unwrap();
        let real = self.environment.insert("PATH".into(), "".into()).unwrap();
        let path = [self.base.join("bin")]
            .into_iter()
            .chain(std::env::split_paths(&real));
        let path = std::env::join_paths(path).unwrap();
        self.environment.insert("PATH".into(), path);
        self.environment.insert("REAL_PATH".into(), real);
        self.environment
            .remove("CARGO".as_ref() as &std::ffi::OsStr);
    }
}

/// Each listed test as its binary ID and name.
fn names(tests: &Json) -> Vec<String> {
    let tests = tests.as_array().unwrap_or_else(|| panic!("{tests}"));
    let name = |test: &Json| {
        let (binary, name) = (test["binary"].as_str(), test["test"].as_str());
        format!("{} {}", binary.unwrap(), name.unwrap())
    };
    tests.iter().map(name).collect()
}

fn recovery(report: &Json) -> &str {
    report["failure"]["recovery"].as_str().unwrap()
}

/// The second refresh must not see the change that the first one handled.
// @mara verifies REQ-DIFF-COLLECTION
// @mara verifies REQ-REFRESH-OUTCOME
// @mara verifies REQ-WORKSPACE-CHANGES
// @mara verifies ADR-REFRESH-POINT
// @mara verifies ADR-COLLECT-REPORT
#[test]
fn successive_refreshes_rerun_only_what_each_change_affects() {
    for in_git in [true, false] {
        let project = collected(in_git, &[]);
        let first = project.load().refresh.revision;
        let first = first.map(|revision| revision.as_str().to_owned());
        assert_eq!(first.is_some(), in_git);

        // Only a rule connects this file to a test.
        let second = project.edit("schemas/table.json", "{}", "[]");
        let report = project.refreshed(&[], &["app::cli reads"], &[]);
        // The test ran the same code as before.
        assert_eq!(report["result"], "unchanged-coverage");
        assert_eq!(project.selected(), [""; 0]);

        let third = project.edit(LIBRARY, "{ 2 }", "{ 3 }");
        let writers = project.selected();
        assert_eq!(writers, ["app::cli writes", "store::other writes"]);
        let report = project.refreshed(&[], &["app::cli writes", "store::other writes"], &[]);
        assert_eq!(report["result"], "new-coverage");
        assert_eq!(project.selected(), [""; 0]);

        // Each revision that supplied coverage is there beside the one that was checked.
        let origins = report["origins"].as_array().unwrap().iter();
        let origins = origins.map(|commit| commit["revision"].as_str().unwrap());
        let origins: BTreeSet<_> = origins.collect();
        let expected = [&first, &second, &third].into_iter().flatten();
        assert_eq!(origins, expected.map(String::as_str).collect());
    }
}

// @mara verifies REQ-DIFF-COLLECTION
// @mara verifies REQ-REFRESH-OUTCOME
// @mara verifies ADR-REFRESH-POINT
#[test]
fn a_refresh_without_affected_tests_runs_none_and_advances() {
    for in_git in [true, false] {
        let project = collected(in_git, &[]);
        let before = project.load();
        project.edit(LIBRARY, "{ 1 }", "{ 1 } // One.");
        let report = project.refreshed(&[], &[], &[]);
        assert_eq!(report["result"], "unchanged-coverage");
        let after = project.load();
        assert_eq!(before.refresh.revision != after.refresh.revision, in_git);

        // A filter that hides only unaffected tests takes nothing away.
        project.edit("schemas/table.json", "{}", "[]");
        project.refreshed(&["-E", "binary(cli)"], &["app::cli reads"], &[]);
        project.edit(LIBRARY, "// One.", "// 1.");
        let output = project.run(&["collect", "--diff", "--", "-E", "none()"]);
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(text.contains("tests: 6 (0 ran, 6 retained)"), "{text}");
    }
}

// @mara verifies REQ-DIFF-COLLECTION
// @mara verifies ADR-REFRESH-POINT
// @mara verifies ADR-COLLECT-REPORT
#[test]
fn an_unbounded_change_collects_in_full_and_names_the_path() {
    for in_git in [true, false] {
        let mut project = collected(in_git, &[]);
        project.edit("notes.txt", "1", "2");
        project.edit(LIBRARY, "{ 1 }", "{ 9 }");
        project.mode("fail");
        let report = project.refused(&["--no-fail-fast"], "tests-failed");
        assert_eq!(report["fallback_paths"], json!(["notes.txt"]));
        assert_eq!(names(&report["failed"]), ["store::data reads"]);
        assert_eq!(project.ran(), EVERY);

        // The failed attempt left the comparison point where it was.
        project.mode("");
        let report = project.refreshed(&[], &EVERY, &[]);
        assert_eq!(report["fallback_paths"], json!(["notes.txt"]));
        assert_eq!(report["reasons"], json!([]));
        let report = project.refreshed(&[], &[], &[]);
        assert_eq!(report["fallback_paths"], json!([]));
    }
}

// @mara verifies REQ-DIFF-COLLECTION
// @mara verifies ADR-COLLECT-REPORT
#[test]
fn an_incompatible_baseline_collects_in_full_and_names_the_inputs() {
    let mut project = collected(true, &[]);
    project
        .environment
        .insert("DECLARED".into(), "changed".into());
    let selected = project.json(&["select", "--json"]);
    assert_eq!(selected["cause"], "incompatible-baseline");

    // Every stored test needs a refresh now, so no filter may hide one.
    let report = project.refused(&["-E", "not binary(perf)"], "hidden-tests");
    assert_eq!(names(&report["hidden"]), ["store::perf reads"]);
    assert_eq!(report["reasons"], selected["reasons"]);

    let report = project.refreshed(&[], &EVERY, &[]);
    assert_eq!(report["reasons"], selected["reasons"]);
    assert_eq!(report["reasons"][0]["input"], "env:DECLARED");
    assert_eq!(report["fallback_paths"], json!([]));
}

// @mara verifies REQ-DIFF-COLLECTION
// @mara verifies REQ-TEST-SCOPE
// @mara verifies ADR-REFRESH-POINT
// @mara verifies ADR-COLLECT-REPORT
#[test]
fn a_filter_cannot_hide_an_affected_test() {
    for in_git in [true, false] {
        let project = collected(in_git, &[]);
        let filter = ["-E", "not binary(data) & not binary(cli)"];
        project.edit(LIBRARY, "{ 1 }", "{ 9 }");
        let report = project.refused(&filter, "hidden-tests");
        assert_eq!(
            names(&report["hidden"]),
            ["app::cli reads", "store::data reads"]
        );
        assert_eq!(report["failure"]["previous_baseline"], "intact");
        let reason = report["failure"]["reason"].as_str().unwrap();
        assert!(reason.contains("store::data reads"), "{reason}");
        assert!(recovery(&report).contains("filter"), "{report}");
        assert_eq!(project.ran(), [""; 0]);
        project.refreshed(&[], &READERS, &[]);

        // Only a rule reaches the hidden test.
        project.edit("schemas/table.json", "{}", "[]");
        let report = project.refused(&filter, "hidden-tests");
        assert_eq!(names(&report["hidden"]), ["app::cli reads"]);

        // An unbounded change affects every stored test.
        project.edit("notes.txt", "1", "2");
        let report = project.refused(&filter, "hidden-tests");
        assert_eq!(names(&report["hidden"]), EVERY[..3]);
        assert_eq!(report["fallback_paths"], json!(["notes.txt"]));
        assert_eq!(project.ran(), [""; 0]);
    }
}

// @mara verifies REQ-DIFF-COLLECTION
// @mara verifies REQ-REFRESH-OUTCOME
// @mara verifies REQ-COLLECTION-RESULTS
#[test]
fn known_gaps_run_again_and_a_new_loss_is_no_unchanged_coverage() {
    let mut project = collected(true, &[]);
    project.edit(DATA, "store::read() > 0", "store::read() > 0 && true");
    project.mode("lose");
    let data = ["store::data reads"];
    let report = project.refreshed(&[], &data, &[]);
    assert_eq!(report["result"], "new-coverage");
    assert_eq!(names(&report["gaps"]), data);

    // Nothing changed, but the gap makes the test run.
    project.commit();
    let report = project.refreshed(&[], &data, &[]);
    assert_eq!(report["result"], "unchanged-coverage");
    assert_eq!(names(&report["gaps"]), data);
    assert_eq!(names(&report["losses"]), data);

    // Updating other tests beside the gap stores new coverage.
    project.edit(LIBRARY, "{ 2 }", "{ 3 }");
    let ran = [
        "app::cli writes",
        "store::data reads",
        "store::other writes",
    ];
    let report = project.refreshed(&[], &ran, &[]);
    assert_eq!(report["result"], "new-coverage");
    assert_eq!(names(&report["gaps"]), data);

    // The gap also counts for a hidden test.
    let report = project.refused(&["-E", "not binary(data)"], "hidden-tests");
    assert_eq!(names(&report["hidden"]), data);

    project.mode("");
    let report = project.refreshed(&[], &data, &[]);
    assert_eq!(report["result"], "new-coverage");
    assert_eq!(report["gaps"], json!([]));
}

/// No collection stores such a baseline, so the test does.
// @mara verifies REQ-REFRESH-OUTCOME
// @mara verifies REQ-COLLECTION-RESULTS
#[test]
fn a_refresh_without_usable_coverage_can_only_confirm_known_gaps() {
    let mut project = collected(false, &[]);
    let store = |project: &Project, gap, tests| {
        let mut baseline = project.load();
        let started_from = Some(baseline.identity());
        for evidence in baseline.tests.values_mut().take(tests) {
            let gaps = Gaps::new([gap]).unwrap();
            evidence.coverage = TestCoverage::Missing { gaps };
        }
        publish(&project.file(), &baseline, started_from).unwrap();
    };
    store(&project, Gap::NoProfile, EVERY.len());
    project.mode("lose all");
    let report = project.refreshed(&[], &EVERY, &[]);
    assert_eq!(report["result"], "unchanged-coverage");

    // One of the gaps differs now.
    store(&project, Gap::UnusableProfile, 1);
    project.refused(&[], "no-usable-coverage");
}

/// Under the profile `ci`, the performance binary is no part of the baseline.
// @mara verifies REQ-EXECUTED-SET
// @mara verifies REQ-TEST-SCOPE
// @mara verifies REQ-DIFF-COLLECTION
// @mara verifies ADR-EXACT-EXECUTION
#[test]
fn a_named_profile_refreshes_one_case_and_no_namesake() {
    let ci = ["--profile", "ci"];
    let mut project = collected(true, &ci);
    let stored: Vec<_> = project.evidence().into_keys().collect();
    assert_eq!(stored, EVERY[..5]);
    project.edit(DATA, "store::read() > 0", "store::read() > 0 && true");
    project.refreshed(&ci, &["store::data reads"], &[]);

    // Nextest gets another case than the planned one. The totals still agree.
    project.edit(DATA, "&& true", "&& !false");
    project.wrap_cargo(
        r#"case " $* " in *" nextest run "*)
            for argument; do
                shift
                set -- "$@" "$(printf %s "$argument" | sed 's/^binary_id(=store::data)/binary_id(=store::perf)/')"
            done ;;
        esac"#,
    );
    let report = project.refused(&ci, "missing-results");
    assert_eq!(names(&report["missing"]), ["store::data reads"]);
    assert_eq!(names(&report["unexpected"]), ["store::perf reads"]);
    assert_eq!(project.ran(), ["store::perf reads"]);
}

// @mara verifies REQ-DIFF-COLLECTION
// @mara verifies REQ-TEST-SCOPE
// @mara verifies ADR-TWO-INVENTORIES
#[test]
fn only_a_confirmed_removal_loses_stored_coverage() {
    let project = collected(true, &[]);
    let data = project.root().join(DATA);

    // Each request leaves out tests that still exist. Nextest does not even list the binaries of
    // the last one.
    project.refreshed(&["-E", "not binary(data)"], &[], &[]);
    project.refreshed(&["-E", "binary(other)"], &[], &[]);
    project.refreshed(&["--platform-filter", "host"], &[], &[]);

    fs::rename(&data, data.with_file_name("moved.rs")).unwrap();
    project.commit();
    let stale = ["store::data reads"];
    // A new file can affect its whole package and the packages that depend on it.
    let (report, output) = project.diff(&[]);
    assert_eq!(output.status.code(), Some(0), "{report} {output:?}");
    assert_eq!(report["result"], "new-coverage");
    assert_eq!(report["ran"], 6);
    assert_eq!(names(&report["removed"]), stale);
    // The case still writes its old name into the log.
    assert_eq!(project.ran(), EVERY);
    let mut expected = EVERY.map(|name| name.replace("::data", "::moved"));
    expected.sort();
    assert!(project.evidence().into_keys().eq(expected));

    // No other package depends on `app`, so the tests of `store` keep their evidence.
    let extra = project.root().join("crates/app/tests/extra.rs");
    fs::write(&extra, "#[test] fn old() {}\n").unwrap();
    project.commit();
    let (report, _) = project.diff(&[]);
    assert_eq!(
        (&report["ran"], &report["retained"]),
        (&json!(3), &json!(4))
    );
    project.ran();
    fs::remove_file(extra).unwrap();
    project.commit();
    let filter = ["-E", "not package(store)"];
    let report = project.refreshed(&filter, &EVERY[..2], &["app::extra old"]);
    assert_eq!(report["result"], "new-coverage");
    assert_eq!(report["retained"], 4);

    // A failed build confirms nothing.
    fs::remove_file(project.root().join("crates/store/tests/perf.rs")).unwrap();
    project.edit(LIBRARY, "{ 1 }", "{ missing }");
    project.refused(&[], "build-failed");
}

/// The build of such a request lacks tests that still exist.
// @mara verifies REQ-DIFF-COLLECTION
// @mara verifies ADR-TWO-INVENTORIES
#[test]
fn a_request_for_fewer_packages_or_targets_removes_nothing() {
    let project = collected(true, &["--workspace"]);
    let report = project.refused(&["--package", "app"], "hidden-tests");
    assert_eq!(names(&report["hidden"]), EVERY[2..]);
    assert_eq!(report["reasons"][0]["input"], "packages");
    assert!(recovery(&report).contains("package"), "{report}");
    let report = project.refused(&["--workspace", "--test", "cli"], "hidden-tests");
    assert_eq!(names(&report["hidden"]), EVERY[2..]);
    assert_eq!(project.ran(), [""; 0]);

    // The same request can still confirm that a test is gone from the whole workspace.
    fs::remove_file(project.root().join(DATA)).unwrap();
    project.commit();
    let packages = ["--package", "app", "--package", "store"];
    let left: Vec<_> = EVERY
        .into_iter()
        .filter(|name| !name.contains("data"))
        .collect();
    let report = project.refreshed(&packages, &left, &["store::data reads"]);
    assert_eq!(report["reasons"][0]["input"], "packages");

    // Without any test left, there is nothing to run and nothing to keep. Nextest rejects a
    // profile that names a binary without a match.
    project.edit(".config/nextest.toml", "not binary(perf)", "all()");
    for package in ["store", "app"] {
        fs::remove_dir_all(project.root().join(format!("crates/{package}/tests"))).unwrap();
    }
    project.commit();
    let report = project.refreshed(&packages, &[], &left);
    assert_eq!(
        (&report["tests"], &report["result"]),
        (&json!(0), &json!("new-coverage"))
    );
}

/// Looking for a test in the whole workspace builds `app` with a feature that the request lacks. The
/// hits of that program would match no build ID of the requested one.
// @mara verifies REQ-DIFF-COLLECTION
// @mara verifies ADR-TWO-INVENTORIES
#[test]
fn a_search_of_the_whole_workspace_leaves_the_requested_build_in_place() {
    let project = workspace(false);
    let root = project.root();
    project.edit(
        "crates/store/Cargo.toml",
        "[dependencies]",
        "[features]\nloud = []\n[dependencies]",
    );
    project.edit(
        LIBRARY,
        "{ 1 }",
        "{ if cfg!(feature = \"loud\") { 100 } else { 1 } }",
    );
    write(
        &root,
        "crates/loud/Cargo.toml",
        "[package]\nname = \"loud\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\
         [dependencies]\nstore = { path = \"../store\", features = [\"loud\"] }\n",
    );
    write(&root, "crates/loud/src/lib.rs", "");
    project.edit("crates/app/tests/cli.rs", "run(&[]);", "run(&[]); quiet();");
    let quiet = "fn quiet() {\n    \
                 let output = std::process::Command::new(env!(\"CARGO_BIN_EXE_app\")).output();\n    \
                 assert_eq!(output.unwrap().stdout, b\"1\\n\");\n}\n";
    project.edit(
        "crates/app/tests/cli.rs",
        "fn run(",
        &format!("{quiet}fn run("),
    );
    let old = "#[test] fn old() {}\n";
    write(&root, "crates/app/tests/old.rs", old);
    let full = project.run(&["collect", "--full", "--", "--package", "app"]);
    assert_eq!(full.status.code(), Some(0), "{full:?}");
    project.ran();

    fs::remove_file(root.join("crates/app/tests/old.rs")).unwrap();
    let request = ["--package", "app", "--tests"];
    let report = project.refreshed(&request, &EVERY[..2], &["app::old old"]);
    assert_eq!(report["gaps"], json!([]));
}

// @mara verifies REQ-DIFF-COLLECTION
// @mara verifies REQ-PUBLISH-BASELINE
// @mara verifies REQ-EXIT-STATUS
#[test]
fn a_disturbed_refresh_changes_no_byte_of_the_baseline() {
    let mut project = collected(true, &[]);
    let change = "store::read() > 0 && true";
    project.edit(DATA, "store::read() > 0", change);
    project.mode("fail");
    let report = project.refused(&[], "tests-failed");
    assert_eq!(names(&report["failed"]), ["store::data reads"]);
    project.mode("no record");
    let report = project.refused(&[], "missing-results");
    assert_eq!(names(&report["unaccounted"]), ["store::data reads"]);
    project.mode("edit");
    let report = project.refused(&[], "changed-inputs");
    assert_eq!(report["paths"], json!(["notes.txt"]));
    // The edit is still there.
    project.mode("");
    project.ran();
    let report = project.refused(&[], "dirty-checkout");
    assert_eq!(report["paths"], json!(["notes.txt"]));
    assert_eq!(project.ran(), [""; 0]);

    git(&project.root(), &["checkout", "-q", "notes.txt"]);
    project.refreshed(&[], &["store::data reads"], &[]);
}

// @mara verifies REQ-DIFF-COLLECTION
// @mara verifies REQ-INPUT-RULES
#[test]
fn a_rule_that_nextest_rejects_refuses_the_refresh() {
    let project = workspace(false);
    project.edit(
        "Cargo.toml",
        "binary(cli) & test(reads)",
        "no_such_predicate(x)",
    );
    let full = project.run(&["collect", "--full"]);
    assert_eq!(full.status.code(), Some(0), "{full:?}");
    project.edit("schemas/table.json", "{}", "[]");
    let report = project.refused(&[], "discovery-failed");
    let reason = report["failure"]["reason"].as_str().unwrap();
    assert!(reason.contains("ripple.rule[0].filterset"), "{reason}");
    assert!(recovery(&report).contains("filterset"), "{report}");
}

// @mara verifies REQ-DIFF-COLLECTION
// @mara verifies REQ-FORMAT-VERSIONS
// @mara verifies ADR-COLLECT-REPORT
#[test]
fn a_refresh_needs_a_readable_baseline() {
    let project = workspace(false);
    let refused = |cause, previous| {
        let report = project.refused(&[], cause);
        assert_eq!(report["failure"]["previous_baseline"], previous);
        let recovery = recovery(&report);
        assert!(
            recovery.contains("cargo ripple collect --full"),
            "{recovery}"
        );
        assert!(!project.root().join("target/ripple/build").exists());
        assert_eq!(project.ran(), [""; 0]);
    };
    refused("missing-baseline", "absent");
    assert!(!project.root().join("target").exists());

    let full = project.run(&["collect", "--full"]);
    assert_eq!(full.status.code(), Some(0), "{full:?}");
    project.ran();
    let bytes = fs::read(project.file()).unwrap();
    let connection = Connection::open(project.file()).unwrap();
    connection.pragma_update(None, "user_version", 99).unwrap();
    drop(connection);
    refused("unreadable-baseline", "unverified");
    fs::write(project.file(), &bytes[..bytes.len() / 2]).unwrap();
    refused("unreadable-baseline", "unverified");
    fs::write(project.file(), "text").unwrap();
    refused("unreadable-baseline", "unverified");
}

// @mara verifies REQ-JSON
#[test]
fn a_collection_takes_exactly_one_mode() {
    let project = workspace(false);
    let both = project.json(&["collect", "--full", "--diff", "--json"]);
    assert_eq!(both["outcome"], "invalid-request", "{both}");
    let none = project.json(&["collect", "--json"]);
    assert_eq!(none["outcome"], "invalid-request", "{none}");
    let reason = none["failure"]["reason"].as_str().unwrap();
    assert!(
        reason.contains("--full") && reason.contains("--diff"),
        "{reason}"
    );
    assert!(!project.root().join("target").exists());
}
