//! Runs `cargo ripple select` after real collections of a workspace with two crates. No selection
//! may change the baseline, its directory, or the checkout.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, Permissions};
use std::os::unix::fs::{PermissionsExt as _, symlink};
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use cargo_ripple::PackageName;
use cargo_ripple::baseline::store::DEFAULT_PATH;
use cargo_ripple::nextest::{Nextest, TestBinaryId, TestId};
use rusqlite::Connection;
use rustix::process::{Pid, Signal, kill_process};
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

const MANIFEST: &str = r#"[workspace]
members = ["crates/*"]
resolver = "3"

[workspace.metadata.ripple]
version = 1

[[workspace.metadata.ripple.rule]]
paths = ["schemas/**"]
filterset = "binary(cli) & test(reads)"

[[workspace.metadata.ripple.rule]]
paths = ["broken/**"]
filterset = "no_such_predicate(x)"
"#;

const STORE: &str = "\
pub fn read() -> u8 { 1 }
pub fn write() -> u8 { 2 }
#[cfg(unix)]
pub fn sync() -> u8 { 3 }
#[cfg(not(unix))]
pub fn sync() -> u8 { 4 }
macro_rules! limit { () => { 5 }; }
pub fn limit() -> u8 { limit!() }
";

const MAIN: &str = "\
fn read() { println!(\"{}\", store::read()); }
fn write() { println!(\"{}\", store::write()); }
fn main() {
    match std::env::args().nth(1).as_deref() {
        Some(\"read\") => read(),
        _ => write(),
    }
}
";

const CLI: &str = "\
fn run(command: &str) {
    let status = std::process::Command::new(env!(\"CARGO_BIN_EXE_app\")).arg(command).status();
    assert!(status.unwrap().success());
}
#[test] fn reads() { run(\"read\"); }
#[test] fn writes() { run(\"write\"); }
";

/// Both binaries of `store` have a test with this name.
const READS: &str = "#[test] fn reads() { assert!(store::read() > 0); }\n";
const LIBRARY: &str = "crates/store/src/lib.rs";
const EVERY: [&str; 6] = [
    "app::cli reads",
    "app::cli writes",
    "store::data reads",
    "store::other reads",
    "store::other syncs",
    "store::other writes",
];

/// Refuses and records every call except the ones that only read.
const CARGO: &str = r#"#!/bin/sh
case "$*" in
    "metadata --no-deps "* | "-Zunstable-options config get "* | "nextest --version" | "-V") ;;
    *) echo "cargo $*" >> "$SCRATCH/refused"; exit 97 ;;
esac
PATH="$REAL_PATH" exec cargo "$@"
"#;

/// Names its process and waits if `BLOCK` is set. It does not name the variable for Cargo, or the
/// baseline would not fit and Ripple would not build. Cargo runs it again after an edit in its package.
const BUILD_SCRIPT: &str = "\
fn main() {
    if std::env::var_os(\"BLOCK\").is_none() { return; }
    let scratch = std::path::PathBuf::from(std::env::var_os(\"SCRATCH\").unwrap());
    std::fs::write(scratch.join(\"staged\"), std::process::id().to_string()).unwrap();
    std::fs::rename(scratch.join(\"staged\"), scratch.join(\"blocked\")).unwrap();
    std::thread::sleep(std::time::Duration::from_secs(60));
}
";

/// The files of the fixture, without Git or ignore rules.
fn workspace() -> Project {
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
    let other = "#[test] fn writes() { assert_eq!(store::write(), 2); }\n\
                 #[test] fn syncs() { assert!(store::sync() > 0); }\n";
    write(&root, "crates/store/src/lib.rs", STORE);
    write(&root, "crates/store/tests/data.rs", READS);
    write(
        &root,
        "crates/store/tests/other.rs",
        &format!("{READS}{other}"),
    );
    write(&root, "crates/app/src/main.rs", MAIN);
    write(&root, "crates/app/tests/cli.rs", CLI);
    write(&root, "schemas/table.json", "{}");
    write(&root, "broken/notes.txt", "1");
    write(&root, "shared.txt", "1");
    write(
        &root,
        ".config/nextest.toml",
        "[profile.ci]\ndefault-filter = \"not test(writes)\"\n",
    );
    project
}

/// A checkout with a baseline for these options of nextest.
fn collected(suite: &[&str]) -> Project {
    let project = workspace();
    let root = project.root();
    write(&root, ".gitignore", "target/\n");
    git(&root, &["init", "-q"]);
    project.commit();

    let output = project.run(&[&["collect", "--full", "--json", "--"], suite].concat());
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    // The collection wrote the lockfile. Its content is in the baseline.
    project.commit();
    project
}

impl Project {
    fn root(&self) -> PathBuf {
        self.base.join("ws")
    }

    fn commit(&self) {
        git(&self.root(), &["add", "."]);
        git(&self.root(), &["commit", "-q", "-m", "change"]);
    }

    /// Return to the collected state.
    fn restore(&self) {
        git(&self.root(), &["reset", "-q", "--hard"]);
        git(&self.root(), &["clean", "-q", "-d", "--force"]);
    }

    fn edit(&self, path: &str, before: &str, after: &str) {
        let path = self.root().join(path);
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains(before), "{text}");
        fs::write(path, text.replacen(before, after, 1)).unwrap();
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(RIPPLE);
        command
            .arg("ripple")
            .args(args)
            .current_dir(self.root())
            .env_clear()
            .envs(&self.environment);
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    /// From now on, a call that builds or lists tests fails and leaves a record.
    fn refuse_builds(&mut self) {
        let cargo = self.base.join("bin/cargo");
        self.write("bin/cargo", CARGO);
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

    fn refused(&self) -> bool {
        self.base.join("refused").exists()
    }

    /// The report, which must agree with the exit status and with the contract of its fields.
    fn select(&self, args: &[&str]) -> Json {
        let store = self.root().join(DEFAULT_PATH);
        let state = || {
            let changes = git(&self.root(), &["status", "--porcelain", "-uall"]);
            (
                listing(store.parent().unwrap()),
                fs::read(self.root().join("Cargo.lock")).ok(),
                changes,
            )
        };
        let before = state();
        assert!(!before.0.is_empty());
        let output = self.run(&[&["select", "--json"], args].concat());
        assert_eq!(before, state());

        let report: Json = serde_json::from_slice(&output.stdout)
            .unwrap_or_else(|error| panic!("{error}: {output:?}"));
        assert_eq!(report["report"], "select");
        assert_eq!(report["version"], 1);
        let (outcome, status) = match report["selection"].as_str() {
            Some("tests") => ("success", 0),
            Some("full-suite") => ("no-safe-selection", 4),
            None => ("error", 1),
            other => panic!("{other:?}"),
        };
        assert_eq!(report["outcome"], outcome, "{report}");
        assert_eq!(output.status.code(), Some(status), "{report}");
        assert_eq!(report["failure"].is_null(), status == 0, "{report}");
        assert_eq!(report["cause"].is_null(), status != 4, "{report}");
        assert_eq!(report["tests"].is_null(), status != 0, "{report}");
        report
    }

    /// The identity that `status` reports.
    fn identity(&self, args: &[&str]) -> Json {
        let output = self.run(&[&["status", "--json"], args].concat());
        let report: Json = serde_json::from_slice(&output.stdout).unwrap();
        assert!(report["identity"].is_string(), "{report}");
        report["identity"].clone()
    }
}

/// Each selected test as its binary ID and name, with its reasons.
fn tests(report: &Json) -> BTreeMap<String, Json> {
    let tests = report["tests"].as_array();
    let tests = tests.unwrap_or_else(|| panic!("{report}")).iter();
    let named = tests.map(|test| {
        let field = |name: &str| test[name].as_str().unwrap();
        let (package, binary) = (field("package"), field("binary"));
        assert!(binary.starts_with(package), "{test}");
        let reasons = test["reasons"].clone();
        assert!(!reasons.as_array().unwrap().is_empty(), "{test}");
        (format!("{binary} {}", field("test")), reasons)
    });
    named.collect()
}

fn names(report: &Json) -> Vec<String> {
    tests(report).into_keys().collect()
}

// @mara verifies ADR-SELECT-REPORT
// @mara verifies REQ-SELECTION-REPORT
// @mara verifies REQ-RUN-PLAN
// @mara verifies REQ-EXIT-STATUS
// @mara verifies REQ-READ-ONLY
#[test]
fn a_full_suite_answer_names_its_cause_and_starts_no_build() {
    let mut project = collected(&[]);
    project.refuse_builds();
    let identity = project.identity(&[]);
    let file = project.root().join(DEFAULT_PATH);

    let missing = project.select(&["--baseline", "none.sqlite"]);
    let recovery = missing["failure"]["recovery"].as_str().unwrap();
    assert!(recovery.contains("full suite"), "{recovery}");
    let mut expected = missing.clone();
    expected.as_object_mut().unwrap().remove("failure");
    assert_eq!(
        expected,
        json!({
            "report": "select",
            "version": 1,
            "outcome": "no-safe-selection",
            "selection": "full-suite",
            "cause": "missing-baseline",
            "baseline": project.root().join("none.sqlite"),
        })
    );
    assert_eq!(missing["failure"]["previous_baseline"], "absent");

    let other = project.base.join("other.sqlite");
    fs::copy(&file, &other).unwrap();
    let connection = Connection::open(&other).unwrap();
    connection.pragma_update(None, "user_version", 99).unwrap();
    drop(connection);
    let report = project.select(&["--baseline", "../other.sqlite"]);
    assert_eq!(report["cause"], "other-format");
    assert_eq!(report["failure"]["previous_baseline"], "unverified");
    assert!(report["identity"].is_null() && report["changes"].is_null());

    let release = ["--", "--release"];
    let report = project.select(&release);
    assert_eq!(report["cause"], "incompatible-baseline");
    assert_eq!(report["identity"], identity);
    assert_eq!(report["failure"]["previous_baseline"], "intact");
    assert!(report["changes"].is_null(), "{report}");
    let status = project.run(&[&["status", "--json"], &release[..]].concat());
    let status: Json = serde_json::from_slice(&status.stdout).unwrap();
    assert!(!status["reasons"].is_null());
    assert_eq!(report["reasons"], status["reasons"]);

    // A build would write the lockfile that is missing here.
    fs::remove_file(project.root().join("Cargo.lock")).unwrap();
    let report = project.select(&[]);
    assert_eq!(report["cause"], "incompatible-baseline");
    assert_eq!(report["reasons"][0]["input"], "lockfile");
    project.restore();

    project.write("ws/shared.txt", "2");
    project.edit(LIBRARY, "{ 1 }", "{ 9 }");
    let mut report = project.select(&[]);
    assert_eq!(report["cause"], "unbounded-change");
    assert_eq!(report["identity"], identity);
    assert_eq!(report["baseline"], json!(file));
    assert!(report["reasons"].is_null());
    let program = |kind: &str, package: &str, name: &str| json!({ "kind": kind, "package": package, "name": name });
    let programs = report["changes"][0]["programs"].take();
    let programs = programs.as_array().unwrap();
    assert!(
        programs.contains(&program("executable", "app", "app")),
        "{programs:?}"
    );
    report["changes"][0]["programs"] = json!([]);
    assert_eq!(
        report["changes"],
        json!([
            {
                "path": LIBRARY, "change": "modified", "effect": "tests", "causes": [],
                "packages": [], "covering_tests": 6, "programs": [],
            },
            {
                "path": "shared.txt", "change": "modified", "effect": "unbounded",
                "causes": ["unexplained"], "packages": [], "covering_tests": 0, "programs": [],
            },
        ])
    );
    assert!(!project.refused(), "a full-suite answer called a build");

    // The same program notices a build once every change is bounded.
    project.write("ws/shared.txt", "1");
    let report = project.select(&[]);
    assert_eq!(report["outcome"], "error");
    assert!(project.refused());
}

// @mara verifies ADR-SELECT-REPORT
// @mara verifies REQ-SELECTION-REPORT
// @mara verifies REQ-RUN-PLAN
// @mara verifies REQ-TEST-SCOPE
// @mara verifies REQ-ITEM-CHANGES
// @mara verifies REQ-UNCERTAIN-CHANGES
// @mara verifies REQ-INPUT-RULES
// @mara verifies REQ-BASELINE-IDENTITY
#[test]
fn a_selection_traces_each_test_to_the_changes_that_reach_it() {
    let project = collected(&[]);
    let report = project.select(&[]);
    assert_eq!(report["tests"], json!([]));
    assert_eq!(report["changes"], json!([]));
    assert_eq!(report["identity"], project.identity(&[]));

    // Only a comment differs.
    project.edit(LIBRARY, "{ limit!() }", "{ limit!() } // Five.");
    let report = project.select(&[]);
    assert_eq!(report["tests"], json!([]));
    assert_eq!(report["changes"][0]["effect"], "harmless");
    project.restore();

    // One of the two commands in one executable.
    project.edit(
        "crates/app/src/main.rs",
        "\"{}\", store::read()",
        "\"{} \", store::read()",
    );
    let report = project.select(&[]);
    let changed = |path: &str, item: &Json| json!([{ "reason": "changed-item", "path": path, "items": [item] }]);
    let found = tests(&report);
    assert_eq!(found.keys().collect::<Vec<_>>(), ["app::cli reads"]);
    let item = &found["app::cli reads"][0]["items"][0];
    assert!(item.as_str().unwrap().ends_with("read"), "{item}");
    assert_eq!(
        found["app::cli reads"],
        changed("crates/app/src/main.rs", item)
    );
    project.restore();

    // A helper that a command and the tests of both binaries share. The binaries hold tests with
    // the same name.
    project.edit(LIBRARY, "{ 1 }", "{ 9 }");
    let report = project.select(&[]);
    assert_eq!(
        names(&report),
        ["app::cli reads", "store::data reads", "store::other reads"]
    );
    assert_eq!(report["changes"][0]["effect"], "tests");
    let output = project.run(&["select"]);
    assert_eq!(output.status.code(), Some(0));
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(
        text.contains("selected tests: 3\n  app::cli reads: "),
        "{text}"
    );
    project.restore();

    // An input that only a rule connects to a test.
    project.write("ws/schemas/table.json", "[]");
    let report = project.select(&[]);
    let rule = json!([{
        "reason": "path-rule",
        "rule": "workspace.metadata.ripple.rule[0]",
        "paths": ["schemas/table.json"],
    }]);
    assert_eq!(
        tests(&report),
        BTreeMap::from([("app::cli reads".into(), rule)])
    );
    project.restore();

    // Two definitions share the name, and the one that no test ran differs.
    project.edit(LIBRARY, "{ 4 }", "{ 8 }");
    assert_eq!(names(&project.select(&[])), ["store::other syncs"]);
    project.restore();

    // A macro leaves no hit, so the change reaches the package and its dependent.
    project.edit(LIBRARY, "=> { 5 }", "=> { 6 }");
    let report = project.select(&[]);
    assert_eq!(names(&report), EVERY);
    let change = &report["changes"][0];
    assert_eq!(change["effect"], "packages");
    assert_eq!(change["causes"], json!(["outside-functions"]));
    assert_eq!(change["packages"], json!(["app", "store"]));
    let reason = json!({
        "reason": "uncertain-change", "path": LIBRARY, "cause": "outside-functions",
    });
    for (test, reasons) in tests(&report) {
        assert!(
            reasons.as_array().unwrap().contains(&reason),
            "{test}: {reasons}"
        );
    }

    // The caller's filter narrows the eligible tests. It joins no build option and no rule.
    let filtered = names(&project.select(&["--", "-E", "test(reads)"]));
    let reads = |name: &String| name.ends_with(" reads");
    assert!(
        !filtered.is_empty() && filtered.iter().all(reads),
        "{filtered:?}"
    );
    assert!(filtered.len() < EVERY.len());

    // The listing builds where the caller says.
    let elsewhere = project.base.join("elsewhere");
    let report = project.select(&["--", "--target-dir", elsewhere.to_str().unwrap()]);
    assert_eq!(names(&report), EVERY);
    assert!(elsewhere.join("debug").exists());
}

// @mara verifies ADR-SELECT-REPORT
// @mara verifies REQ-EXIT-STATUS
// @mara verifies REQ-INPUT-RULES
#[test]
fn an_error_is_no_selection_and_keeps_what_was_found_out() {
    let project = collected(&[]);
    let failed = |report: &Json, reason: &str| {
        let found = report["failure"]["reason"].as_str().unwrap();
        assert!(found.contains(reason), "{found}");
        assert_eq!(report["outcome"], "error");
    };
    let identity = project.identity(&[]);

    let file = project.root().join(DEFAULT_PATH);
    let mut bytes = fs::read(&file).unwrap();
    let half = bytes.len() / 2;
    bytes.truncate(half);
    fs::write(project.base.join("damaged.sqlite"), bytes).unwrap();
    let report = project.select(&["--baseline", "../damaged.sqlite"]);
    failed(&report, "damaged");
    assert_eq!(report["failure"]["previous_baseline"], "unverified");
    assert!(report["identity"].is_null());
    fs::write(project.base.join("text.sqlite"), "text").unwrap();
    failed(
        &project.select(&["--baseline", "../text.sqlite"]),
        "not a Ripple baseline",
    );

    project.write("ws/broken/notes.txt", "2");
    let report = project.select(&[]);
    failed(&report, "workspace.metadata.ripple.rule[1].filterset");
    assert_eq!(report["identity"], identity);
    assert_eq!(report["changes"][0]["path"], "broken/notes.txt");
    assert_eq!(report["failure"]["previous_baseline"], "intact");
    project.restore();

    project.edit(LIBRARY, "{ 1 }", "{ missing }");
    let report = project.select(&[]);
    failed(&report, "missing");
    assert_eq!(report["changes"][0]["path"], LIBRARY);
}

/// The tests that a named profile excludes are neither eligible nor new.
// @mara verifies REQ-TEST-SCOPE
#[test]
fn a_named_profile_keeps_its_default_filter() {
    let ci = ["--", "--profile", "ci"];
    let project = collected(&ci[1..]);
    assert_eq!(project.select(&ci)["tests"], json!([]));

    project.edit(LIBRARY, "=> { 5 }", "=> { 6 }");
    let eligible = EVERY.iter().filter(|name| !name.ends_with("writes"));
    let eligible: Vec<_> = eligible.collect();
    assert_eq!(
        names(&project.select(&ci)).iter().collect::<Vec<_>>(),
        eligible
    );
    // Another profile is another suite, whatever tests it shares.
    assert_eq!(project.select(&[])["cause"], "incompatible-baseline");
}

// @mara verifies REQ-TEST-SCOPE
// @mara verifies REQ-RUN-PLAN
#[test]
fn a_deleted_or_renamed_binary_leaves_no_stale_id_in_the_selection() {
    let project = collected(&[]);
    let data = project.root().join("crates/store/tests/data.rs");
    // This change selects the stored case of `data` and cases of both crates.
    let edit = || project.edit(LIBRARY, "{ 1 }", "{ 9 }");

    edit();
    assert!(names(&project.select(&[])).contains(&"store::data reads".into()));
    fs::remove_file(&data).unwrap();
    let report = project.select(&[]);
    let found = names(&report);
    assert!(!found.iter().any(|name| name.starts_with("store::data ")));
    for kept in ["app::cli reads", "store::other reads"] {
        assert!(found.contains(&kept.into()), "{found:?}");
    }
    let removed = report["changes"].as_array().unwrap().iter();
    let mut removed = removed.filter(|change| change["change"] == "removed");
    assert_eq!(
        removed.next().unwrap()["path"],
        "crates/store/tests/data.rs"
    );
    project.assert_nextest_runs(&report);
    project.restore();

    edit();
    fs::rename(&data, data.with_file_name("moved.rs")).unwrap();
    let report = project.select(&[]);
    let found = tests(&report);
    assert!(!found.contains_key("store::data reads"));
    let reasons = found["store::moved reads"].as_array().unwrap();
    assert!(
        reasons.contains(&json!({ "reason": "new-test" })),
        "{reasons:?}"
    );
    for kept in ["app::cli reads", "store::other reads"] {
        assert!(found.contains_key(kept), "{found:?}");
    }
    project.assert_nextest_runs(&report);
}

impl Project {
    /// Nextest accepts the selected IDs together and runs exactly those tests.
    fn assert_nextest_runs(&self, report: &Json) {
        let nextest = Nextest {
            working_directory: self.root(),
            environment: std::env::vars_os()
                .map(|(name, _)| (name, None))
                .chain(
                    self.environment
                        .iter()
                        .map(|(name, value)| (name.clone(), Some(value.clone()))),
                )
                .collect(),
            common_args: vec![],
            filter_args: vec![],
        };
        let field = |test: &Json, name: &str| test[name].as_str().unwrap().to_owned();
        let selected = report["tests"].as_array().unwrap().iter();
        let selected: BTreeSet<_> = selected
            .map(|test| TestId {
                binary: TestBinaryId {
                    package: PackageName(field(test, "package")),
                    nextest_id: field(test, "binary"),
                },
                name: field(test, "test"),
            })
            .collect();
        let suite = nextest.discover().unwrap();
        let plan = suite.plan(&selected);
        assert_eq!(plan.tests(), &selected);
        let config = plan.nextest_config(&self.root()).unwrap();
        let mut run = plan.run_command(&config, &self.base).unwrap();
        let output = run.output().unwrap();
        let log = String::from_utf8(output.stderr).unwrap();
        assert!(output.status.success(), "{log}");
        let count = selected.len();
        assert!(
            log.contains(&format!("{count} tests run: {count} passed")),
            "{log}"
        );
    }
}

/// A continuous integration run restores only the baseline, so `target` has no cache mark.
// @mara verifies REQ-WORKSPACE-CHANGES
#[test]
fn build_outputs_are_no_change_after_only_the_baseline_was_restored() {
    for in_git in [true, false] {
        let mut project = workspace();
        let root = project.root();
        if in_git {
            git(&root, &["init", "-q"]);
            project.commit();
        }
        let output = project.run(&["collect", "--full", "--json"]);
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        let baseline = root.join(DEFAULT_PATH);
        let content = fs::read(&baseline).unwrap();
        fs::remove_dir_all(root.join("target")).unwrap();
        fs::create_dir_all(baseline.parent().unwrap()).unwrap();
        fs::write(&baseline, content).unwrap();

        let select = |project: &Project, args: &[&str]| -> Json {
            let output = project.run(&[&["select", "--json"], args].concat());
            serde_json::from_slice(&output.stdout).unwrap()
        };
        project.edit(LIBRARY, "{ 1 }", "{ 9 }");
        let first = select(&project, &[]);
        assert_eq!(first["changes"].as_array().unwrap().len(), 1, "{first}");
        assert_eq!(first["selection"], "tests", "{first}");
        assert!(root.join("target/debug").exists());
        assert!(!root.join("target/CACHEDIR.TAG").exists());
        assert_eq!(select(&project, &[]), first, "in Git: {in_git}");

        // The caller can move the directory, and then `target` still holds outputs.
        fs::create_dir(root.join("moved")).unwrap();
        for _ in 0..2 {
            let moved = select(&project, &["--", "--target-dir", "moved"]);
            assert_eq!(moved, first, "in Git: {in_git}");
        }
        assert!(root.join("moved/debug").exists());
        fs::remove_dir_all(root.join("moved")).unwrap();
        // Cargo no longer names `target`, so nothing leaves out what is in it.
        fs::remove_dir_all(root.join("target/debug")).unwrap();
        fs::remove_file(root.join("target/.rustc_info.json")).unwrap();
        fs::create_dir(root.join("variable")).unwrap();
        project
            .environment
            .insert("CARGO_TARGET_DIR".into(), "variable".into());
        for _ in 0..2 {
            assert_eq!(select(&project, &[]), first, "in Git: {in_git}");
        }
        assert!(root.join("variable/debug").exists());
    }
}

/// A workspace without Git, whose packages have one test each. `shared` includes `data/math.rs`.
fn sources_in_other_directories() -> Project {
    let project = Project::new();
    let root = project.root();
    let package = |name: &str| {
        format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n")
    };
    write(
        &root,
        "Cargo.toml",
        "[workspace]\nmembers = [\"member\", \"shared\"]\nresolver = \"3\"\n",
    );
    write(&root, "other/manifest.toml", &package("member"));
    write(
        &root,
        "member/src/lib.rs",
        "#[test] fn reads() { assert_eq!(std::fs::read_to_string(\"value.txt\").unwrap(), \"1\"); }\n",
    );
    write(&root, "member/value.txt", "1");
    symlink("../other/manifest.toml", root.join("member/Cargo.toml")).unwrap();
    write(&root, "shared/Cargo.toml", &package("shared"));
    write(
        &root,
        "shared/src/lib.rs",
        "include!(\"../../data/math.rs\");\n\
         #[test] fn adds() { assert_eq!(one(), 1); }\n\
         #[test] fn names() { assert_eq!(include_str!(\"../../data/name.txt\"), \"1\"); }\n",
    );
    write(&root, "data/math.rs", "pub fn one() -> u8 { 1 }\n");
    write(&root, "data/name.txt", "1");
    project
}

impl Project {
    fn collect(&self, args: &[&str]) -> Json {
        let output = self.run(&[&["collect", "--full", "--json"], args].concat());
        serde_json::from_slice(&output.stdout).unwrap()
    }

    /// The changed paths and the selected tests, or null if everything runs.
    fn selected(&self, args: &[&str]) -> (Vec<String>, Json) {
        let output = self.run(&[&["select", "--json"], args].concat());
        let report: Json = serde_json::from_slice(&output.stdout).unwrap();
        let changes = report["changes"].as_array();
        let changes = changes.unwrap_or_else(|| panic!("{report}")).iter();
        let paths = changes.map(|change| change["path"].as_str().unwrap().to_owned());
        let tests = match report["tests"].is_null() {
            true => Json::Null,
            false => json!(names(&report)),
        };
        (paths.collect(), tests)
    }
}

/// The manifest of the package is a link, so its real path lies outside the directory.
// @mara verifies REQ-WORKSPACE-CHANGES
#[test]
fn a_target_directory_never_hides_a_package_with_a_linked_manifest() {
    let project = sources_in_other_directories();
    let args = ["--", "--target-dir", "member"];
    assert_eq!(project.collect(&args)["result"], "new-coverage");
    // The build does not read this file, only the test does.
    project.edit("member/value.txt", "1", "2");
    let (paths, tests) = project.selected(&args);
    assert_eq!(paths, ["member/value.txt"]);
    assert_eq!(tests, json!(["member reads"]));
}

/// The second collection must keep what the first one recorded.
// @mara verifies REQ-WORKSPACE-CHANGES
// @mara verifies ADR-COLLECTION-INPUTS
#[test]
fn a_collection_keeps_the_recorded_inputs_in_its_target_directory() {
    let project = sources_in_other_directories();
    // Neither the build nor a hit names this file.
    write(&project.root(), "data/table.csv", "1");
    let args = ["--", "--target-dir", "data"];
    assert_eq!(project.collect(&[])["result"], "new-coverage");
    assert_eq!(project.collect(&args)["result"], "unchanged-coverage");
    project.edit("data/math.rs", "{ 1 }", "{ 2 }");
    project.edit("data/table.csv", "1", "2");
    let (paths, _) = project.selected(&args);
    assert_eq!(paths, ["data/math.rs", "data/table.csv"]);
}

/// The parent of a process. `None` if it has ended, even if nobody has waited for it.
fn parent(process: u32) -> Option<u32> {
    let stat = fs::read_to_string(format!("/proc/{process}/stat")).ok()?;
    let (_, fields) = stat.rsplit_once(") ").unwrap();
    let mut fields = fields.split(' ');
    let state = fields.next().unwrap();
    (!matches!(state, "Z" | "X")).then(|| fields.next().unwrap().parse().unwrap())
}

/// The signal goes to Ripple alone, as `kill` sends it.
// @mara verifies ADR-NODE-API
// @mara verifies ADR-INTERRUPTION
// @mara verifies REQ-READ-ONLY
#[test]
fn an_interrupted_selection_stops_its_build_and_reports_an_error() {
    let project = collected(&[]);
    write(&project.root(), "crates/store/build.rs", BUILD_SCRIPT);
    project.commit();
    let output = project.run(&["collect", "--full", "--json"]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    project.edit(LIBRARY, "{ 1 }", "{ 9 }");
    let store = project.root().join(DEFAULT_PATH);
    let before = listing(store.parent().unwrap());

    let blocked = project.base.join("blocked");
    for (name, signal) in [("SIGINT", Signal::INT), ("SIGTERM", Signal::TERM)] {
        let ripple = project
            .command(&["select", "--json"])
            .env("BLOCK", "1")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let end = Instant::now() + Duration::from_secs(60);
        while !blocked.exists() {
            assert!(Instant::now() < end, "the build did not start");
            std::thread::sleep(Duration::from_millis(5));
        }
        let script = fs::read_to_string(&blocked).unwrap().parse().unwrap();
        fs::remove_file(&blocked).unwrap();
        // The build script, Cargo, and nextest.
        let tools: Vec<u32> = std::iter::successors(Some(script), |process| parent(*process))
            .take_while(|process| *process != ripple.id())
            .collect();
        assert!(tools.len() >= 3, "{tools:?}");

        kill_process(Pid::from_child(&ripple), signal).unwrap();
        let output = ripple.wait_with_output().unwrap();
        let left: Vec<_> = tools
            .iter()
            .filter(|tool| parent(**tool).is_some())
            .collect();
        assert!(left.is_empty(), "{name} left {left:?} of {tools:?}");
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let report: Json = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["outcome"], "error", "{report}");
        assert_eq!(
            report["failure"]["reason"],
            format!("{name} stopped the selection")
        );
        assert_eq!(report["failure"]["previous_baseline"], "intact");
        assert_eq!(before, listing(store.parent().unwrap()));
    }
    assert_eq!(names(&project.select(&[])).len(), 3);
}
