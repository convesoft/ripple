//! Runs `cargo ripple run` on a disposable workspace. Each test of the workspace records its own
//! identity, so what ran is known without the report. No run may change the baseline, its
//! directory, or the checkout, or leave a temporary file.

use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use cargo_ripple::baseline::store::DEFAULT_PATH;
use rustix::process::{Pid, Signal, kill_process};
use serde_json::{Value as Json, json};

#[path = "common/bounded.rs"]
mod bounded;
use bounded::bounded;
mod common;
use common::{git, write};
#[path = "common/listing.rs"]
mod listing;
use listing::listing;
#[path = "common/project.rs"]
mod project;
use project::Project;

const RIPPLE: &str = env!("CARGO_BIN_EXE_cargo-ripple");

/// A file beside the package lies in no package.
const WORKSPACE: &str = "[workspace]\nmembers = [\"app\"]\nresolver = \"3\"\n";

const MANIFEST: &str = "[package]
name = \"app\"
version = \"0.1.0\"
edition = \"2024\"

[lib]
doctest = false
";

const LIBRARY: &str = "\
pub fn read() -> u8 { 1 }
pub fn write() -> u8 { 2 }
pub fn sync() -> u8 { 3 }
";

const HELPERS: &str = r#"use std::io::Write as _;

/// Record which test runs. `MODE` then disturbs the test with this name, or lets it pass.
pub fn start() {
    let variable = |name: &str| std::env::var(name).unwrap_or_default();
    let scratch = std::path::PathBuf::from(variable("SCRATCH"));
    let name = format!("{} {}", variable("NEXTEST_BINARY_ID"), variable("NEXTEST_TEST_NAME"));
    let mut ran = std::fs::File::options();
    let mut ran = ran.create(true).append(true).open(scratch.join("ran")).unwrap();
    ran.write_all(format!("{name}\n").as_bytes()).unwrap();
    println!("output of a test");
    if std::env::var_os("LLVM_PROFILE_FILE").is_some() {
        std::fs::write(scratch.join("profiled"), "").unwrap();
    }
    let mode = variable("MODE");
    assert_ne!(mode, format!("fail {name}"));
    if mode == format!("block {name}") {
        std::fs::write(scratch.join("staged"), std::process::id().to_string()).unwrap();
        std::fs::rename(scratch.join("staged"), scratch.join("blocked")).unwrap();
        std::thread::sleep(std::time::Duration::from_secs(20));
    }
}
"#;

/// The other binary has a test with the same name, which runs other code.
const DATA: &str = "mod helpers;
#[test] fn reads() { helpers::start(); assert!(app::read() > 0); }
";

const OTHER: &str = "mod helpers;
#[test] fn reads() { helpers::start(); assert!(app::sync() > 0); }
#[test] fn syncs() { helpers::start(); assert!(app::sync() > 0); }
#[test] fn writes() { helpers::start(); assert!(app::write() > 0); }
#[test] #[ignore] fn ignored() { helpers::start(); }
";

const NEXTEST: &str = r#"[profile.ci]
default-filter = "not test(writes)"

[profile.ci.junit]
path = "junit.xml"

[profile.conflict.junit]
path = "../../ripple/baseline.sqlite"
"#;

/// Changes the one call that runs the tests, as an edit, a wrapper, or a broken tool could.
const CARGO: &str = r#"#!/bin/sh
export PATH="$REAL_PATH"
case "$1 $2 $MODE" in
    "nextest run remove") sed -i '/fn writes/d' app/tests/other.rs ;;
    "nextest run add") exec cargo "$@" -E 'test(ignored)' ;;
    "nextest run break") exit 101 ;;
    "nextest run skip") exit 0 ;;
    "nextest run pipe") mkfifo target/nextest/ci/junit.xml; exit 0 ;;
    "nextest run wait")
        mkfifo target/nextest/ci/junit.xml
        echo $$ > "$SCRATCH/staged"; mv "$SCRATCH/staged" "$SCRATCH/blocked"
        exec cat /dev/null > target/nextest/ci/junit.xml ;;
    "nextest run damage") echo '<testsuites' > target/nextest/ci/junit.xml; exit 0 ;;
esac
exec cargo "$@"
"#;

/// Replaces the configuration of nextest during a build with `late.toml`, unless that is empty.
const BUILD_SCRIPT: &str = r#"fn main() {
    let late = std::path::PathBuf::from(std::env::var_os("SCRATCH").unwrap()).join("late.toml");
    println!("cargo::rerun-if-changed={}", late.display());
    let config = std::fs::read_to_string(late).unwrap();
    if !config.is_empty() {
        std::fs::write("../.config/nextest.toml", config).unwrap();
    }
}
"#;

const ELIGIBLE: [&str; 4] = [
    "app::data reads",
    "app::other reads",
    "app::other syncs",
    "app::other writes",
];

/// A checkout without a baseline.
fn checkout() -> Project {
    let mut project = Project::new();
    let root = project.root();
    for (path, text) in [
        ("Cargo.toml", WORKSPACE),
        ("app/Cargo.toml", MANIFEST),
        ("app/src/lib.rs", LIBRARY),
        ("app/tests/helpers/mod.rs", HELPERS),
        ("app/tests/data.rs", DATA),
        ("app/tests/other.rs", OTHER),
        ("shared.txt", "1"),
        (".gitignore", "target/\n"),
        (".config/nextest.toml", NEXTEST),
    ] {
        write(&root, path, text);
    }
    fs::create_dir(project.base.join("tmp")).unwrap();
    let scratch = project.base.join("tmp").into();
    project.environment.insert("TMPDIR".into(), scratch);
    git(&root, &["init", "-q"]);
    // Otherwise the first build changes the checkout.
    let mut lock = project.command("cargo", &["generate-lockfile", "--offline"]);
    assert!(lock.output().unwrap().status.success());
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", "change"]);
    project
}

/// The same with a baseline for these options of nextest.
fn collected(suite: &[&str]) -> Project {
    let project = checkout();
    let args = [&["collect", "--full", "--json", "--"], suite].concat();
    let output = project.command(RIPPLE, &args).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(project.base.join("profiled").exists());
    fs::remove_file(project.base.join("profiled")).unwrap();
    project.take_ran();
    project
}

impl Project {
    fn root(&self) -> PathBuf {
        self.base.join("ws")
    }

    fn command(&self, program: &str, args: &[&str]) -> Command {
        let mut command = Command::new(program);
        command
            .args(args)
            .current_dir(self.root())
            .env_clear()
            .envs(&self.environment);
        command
    }

    fn mode(&mut self, mode: &str) {
        self.environment.insert("MODE".into(), mode.into());
    }

    /// Let `MODE` change how Ripple's nextest runs.
    fn wrap_cargo(&mut self) {
        self.write("bin/cargo", CARGO);
        let bin = self.base.join("bin");
        fs::set_permissions(bin.join("cargo"), Permissions::from_mode(0o755)).unwrap();
        let real = self.environment["PATH".as_ref() as &std::ffi::OsStr].clone();
        let path = std::iter::once(bin).chain(std::env::split_paths(&real));
        let path = std::env::join_paths(path).unwrap();
        self.environment.insert("PATH".into(), path);
        self.environment.insert("REAL_PATH".into(), real);
        let cargo: &std::ffi::OsStr = "CARGO".as_ref();
        self.environment.remove(cargo);
    }

    fn edit(&self, before: &str, after: &str) {
        let path = self.root().join("app/src/lib.rs");
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains(before), "{text}");
        fs::write(path, text.replacen(before, after, 1)).unwrap();
    }

    /// The tests that ran since the last call, each as often as it ran.
    fn take_ran(&self) -> Vec<String> {
        let file = self.base.join("ran");
        let text = fs::read_to_string(&file).unwrap_or_default();
        let _ = fs::remove_file(file);
        let mut names: Vec<_> = text.lines().map(str::to_owned).collect();
        names.sort();
        names
    }

    /// Run the command with a umask that lets others read new files. The baseline, everything beside it, and the lockfile stay as they are.
    fn untouched(&self, args: &[&str]) -> Output {
        let store = self.root().join(DEFAULT_PATH);
        // The time of the directory also shows a file that existed only for a moment.
        let state = || {
            let lockfile = fs::read(self.root().join("Cargo.lock")).unwrap();
            (listing(store.parent().unwrap()), lockfile)
        };
        let before = state();
        let shell = ["-c", "umask 022; exec \"$0\" \"$@\"", RIPPLE];
        let output = bounded(self.command("sh", &[&shell, args].concat()));
        assert_eq!(before, state(), "{output:?}");
        self.assert_no_temporary_files();
        assert!(!self.base.join("profiled").exists());
        output
    }

    fn assert_no_temporary_files(&self) {
        let left = fs::read_dir(self.base.join("tmp")).unwrap().count();
        assert_eq!(left, 0, "the command left temporary files");
    }

    /// The report, which must agree with the exit status and with the contract of its fields.
    fn run_with(&self, args: &[&str]) -> (Json, Output) {
        let output = self.untouched(&[&["ripple", "run", "--json"], args].concat());
        let report: Json = serde_json::from_slice(&output.stdout)
            .unwrap_or_else(|error| panic!("{error}: {output:?}"));
        assert_eq!(
            (&report["report"], &report["version"]),
            (&json!("run"), &json!(1))
        );
        let status = match report["outcome"].as_str().unwrap() {
            "success" => 0,
            "error" => 1,
            "tests-failed" => 3,
            other => panic!("{other}"),
        };
        assert_eq!(output.status.code(), Some(status), "{report}");
        assert_eq!(report["failure"].is_null(), status == 0, "{report}");
        for list in ["failed", "missing", "unexpected"] {
            assert!(report[list].is_array(), "{report}");
        }
        (report, output)
    }

    /// Collect with a umask that lets others read new files.
    fn collect(&self, args: &[&str]) -> Json {
        let shell = ["-c", "umask 022; exec \"$0\" \"$@\"", RIPPLE, "collect"];
        let output = bounded(self.command("sh", &[&shell, args].concat()));
        let _ = fs::remove_file(self.base.join("profiled"));
        serde_json::from_slice(&output.stdout).unwrap_or_else(|error| panic!("{error}: {output:?}"))
    }

    fn run(&self, args: &[&str]) -> Json {
        self.run_with(args).0
    }

    /// Run the tests that `select` names for the same arguments, and nothing else.
    fn run_selection(&self, args: &[&str]) -> Vec<String> {
        let output = self.untouched(&[&["select", "--json"], args].concat());
        let selected: Json = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(selected["selection"], "tests", "{selected}");
        assert_eq!(self.take_ran(), [""; 0]);

        let report = self.run(args);
        assert_eq!(report["outcome"], "success", "{report}");
        assert_same_selection(&report, &selected);
        let names = names(&selected["tests"]);
        assert_eq!(self.take_ran(), names);
        assert_eq!(report["executed"], names.len());
        assert!(differences(&report).iter().all(Vec::is_empty));
        names
    }
}

fn wait_until(failure: &str, mut done: impl FnMut() -> bool) {
    let limit = Instant::now() + Duration::from_secs(120);
    while !done() {
        assert!(Instant::now() < limit, "{failure}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// `run` reports everything that `select` reports, without a difference.
fn assert_same_selection(run: &Json, select: &Json) {
    for field in [
        "baseline",
        "identity",
        "selection",
        "cause",
        "reasons",
        "tests",
        "changes",
    ] {
        assert_eq!(run[field], select[field], "{field}");
    }
}

fn names(tests: &Json) -> Vec<String> {
    let tests = tests.as_array().unwrap().iter();
    let names = tests.map(|test| {
        assert_eq!(test["package"], "app");
        let field = |name: &str| test[name].as_str().unwrap();
        format!("{} {}", field("binary"), field("test"))
    });
    names.collect()
}

/// The failed, the missing, and the unexpected tests.
fn differences(report: &Json) -> [Vec<String>; 3] {
    ["failed", "missing", "unexpected"].map(|list| names(&report[list]))
}

/// Every planned test is missing, and no other test is listed.
fn assert_no_results(report: &Json, planned: &[&str]) {
    assert_eq!(report["executed"], 0, "{report}");
    let planned = planned.iter().map(|&test| test.to_owned()).collect();
    assert_eq!(differences(report), [vec![], planned, vec![]], "{report}");
}

fn reason(report: &Json) -> &str {
    report["failure"]["reason"].as_str().unwrap()
}

/// Whether a file below the directory was compiled with coverage instrumentation.
fn is_instrumented(directory: &Path) -> bool {
    fs::read_dir(directory).unwrap().any(|entry| {
        let path = entry.unwrap().path();
        if path.is_dir() {
            return is_instrumented(&path);
        }
        let section = b"__llvm_prf_cnts";
        let content = fs::read(path).unwrap();
        content.windows(section.len()).any(|bytes| bytes == section)
    })
}

// @mara verifies REQ-RUN-PLAN
// @mara verifies REQ-EXECUTED-SET
// @mara verifies REQ-READ-ONLY
// @mara verifies ADR-EXACT-EXECUTION
// @mara verifies ADR-RUN-REPORT
#[test]
fn a_run_executes_what_select_names_until_the_next_collection() {
    let project = collected(&[]);
    assert_eq!(project.run_selection(&[]), [""; 0]);

    // Only one of the two tests with this name ran the function.
    project.edit("{ 1 }", "{ 9 }");
    for _ in 0..2 {
        assert_eq!(project.run_selection(&[]), ["app::data reads"]);
    }
    project.edit("{ 3 }", "{ 8 }");
    let selected = ["app::data reads", "app::other reads", "app::other syncs"];
    assert_eq!(project.run_selection(&[]), selected);
    for filter in [&["--", "syncs"][..], &["--", "-E", "test(syncs)"]] {
        assert_eq!(project.run_selection(filter), ["app::other syncs"]);
    }
    assert!(is_instrumented(&project.root().join("target/ripple")));
    assert!(!is_instrumented(&project.root().join("target/debug")));

    // The baseline still names a test of the binary that is gone.
    let tests = project.root().join("app/tests");
    fs::rename(tests.join("data.rs"), tests.join("moved.rs")).unwrap();
    let mut selected = ELIGIBLE;
    selected[0] = "app::moved reads";
    assert_eq!(project.run_selection(&[]), selected);
}

// @mara verifies REQ-RUN-PLAN
// @mara verifies REQ-EXECUTED-SET
// @mara verifies ADR-EXACT-EXECUTION
#[test]
fn a_named_profile_keeps_its_default_filter_and_its_report() {
    let ci = ["--", "--profile", "ci"];
    let project = collected(&ci[1..]);
    let report = project.root().join("target/nextest/ci/junit.xml");
    fs::remove_file(&report).unwrap();
    project.edit("{ 3 }", "{ 8 }");
    // The second run finds the report of the first one.
    for _ in 0..2 {
        assert_eq!(
            project.run_selection(&ci),
            ["app::other reads", "app::other syncs"]
        );
        assert!(report.exists());
    }
    // The profile excludes the only test of this function.
    project.edit("{ 8 }", "{ 3 }");
    project.edit("{ 2 }", "{ 7 }");
    assert_eq!(project.run_selection(&ci), [""; 0]);
}

// @mara verifies REQ-RUN-PLAN
// @mara verifies REQ-EXIT-STATUS
// @mara verifies REQ-JSON
// @mara verifies ADR-RUN-REPORT
#[test]
fn a_full_suite_names_its_cause_and_runs_every_eligible_test() {
    let project = collected(&[]);
    project.write("ws/shared.txt", "2");
    for (args, cause, eligible) in [
        (&[][..], "unbounded-change", &ELIGIBLE[..]),
        (
            &["--", "--profile", "ci"],
            "incompatible-baseline",
            &ELIGIBLE[..3],
        ),
        (
            &["--baseline", "none.sqlite", "--", "--no-capture"],
            "missing-baseline",
            &ELIGIBLE,
        ),
        (&["--", "syncs"], "unbounded-change", &ELIGIBLE[2..3]),
        (&["--", "-E", "none()"], "unbounded-change", &[]),
    ] {
        let output = project.untouched(&[&["select", "--json"], args].concat());
        assert_eq!(output.status.code(), Some(4));
        let selected: Json = serde_json::from_slice(&output.stdout).unwrap();
        let (report, output) = project.run_with(args);
        assert_eq!(report["outcome"], "success", "{report}");
        assert_eq!(report["selection"], "full-suite");
        assert_eq!(report["cause"], cause);
        assert_same_selection(&report, &selected);
        assert_eq!(project.take_ran(), eligible);
        assert_eq!(report["executed"], eligible.len());

        // The reason comes before the first test.
        let log = String::from_utf8(output.stderr).unwrap();
        let explained = log.find(&format!("running the full suite: {}", reason(&selected)));
        let started = log.find("Nextest run ID").unwrap_or(log.len());
        assert!(explained.is_some_and(|at| at < started), "{log}");
        assert_eq!(eligible.is_empty(), started == log.len(), "{log}");
    }
}

// @mara verifies REQ-RUN-PLAN
// @mara verifies REQ-EXIT-STATUS
// @mara verifies ADR-RUN-REPORT
#[test]
fn a_failed_test_fails_the_run_in_both_modes() {
    let mut project = collected(&[]);
    project.edit("{ 1 }", "{ 9 }");
    project.edit("{ 3 }", "{ 8 }");
    project.mode("fail app::data reads");
    let failed = vec!["app::data reads".to_owned()];
    let all = ["--", "--no-fail-fast"];

    let report = project.run(&all);
    assert_eq!(report["outcome"], "tests-failed");
    assert_eq!(report["selection"], "tests");
    assert_eq!(report["executed"], 3);
    assert_eq!(differences(&report), [failed.clone(), vec![], vec![]]);
    assert_eq!(report["failure"]["previous_baseline"], "intact");
    assert!(reason(&report).contains("app::data reads"));
    project.take_ran();

    // Nextest cancels the other tests, which does not hide the failure.
    let report = project.run(&["--", "--test-threads", "1"]);
    assert_eq!(report["outcome"], "tests-failed");
    assert_eq!(project.take_ran(), failed);
    let missing = ["app::other reads", "app::other syncs"].map(str::to_owned);
    assert_eq!(
        differences(&report),
        [failed.clone(), missing.into(), vec![]]
    );

    let report = project.run(&[&["--baseline", "none.sqlite"][..], &all].concat());
    assert_eq!(report["outcome"], "tests-failed");
    assert_eq!(report["cause"], "missing-baseline");
    assert_eq!(report["executed"], 4);
    assert_eq!(differences(&report), [failed, vec![], vec![]]);
    assert_eq!(report["failure"]["previous_baseline"], "absent");

    let output = project.untouched(&["run"]);
    assert_eq!(output.status.code(), Some(3));
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("\n  failed: app::data reads"), "{text}");
}

// @mara verifies REQ-EXECUTED-SET
// @mara verifies REQ-EXIT-STATUS
// @mara verifies ADR-RUN-REPORT
#[test]
fn a_run_that_differs_from_its_plan_is_an_error_that_names_the_tests() {
    let mut project = checkout();
    project.wrap_cargo();
    let error = |report: &Json, found: &str| {
        assert_eq!(report["outcome"], "error", "{report}");
        assert!(reason(report).contains(found), "{report}");
        assert_eq!(report["failure"]["previous_baseline"], "absent");
    };

    project.mode("add");
    let report = project.run(&[]);
    error(&report, "not planned: app::other ignored");
    let unexpected = vec!["app::other ignored".to_owned()];
    assert_eq!(differences(&report), [vec![], vec![], unexpected]);
    assert_eq!(report["executed"], 5);

    // The profile writes its report to one place, where the last one stays.
    let ci = ["--", "--profile", "ci"];
    project.mode("");
    assert_eq!(project.run(&ci)["outcome"], "success");
    for mode in ["break", "skip"] {
        project.mode(mode);
        for args in [&[][..], &ci] {
            let report = project.run(args);
            error(&report, "reported no test results");
            let eligible = if args.is_empty() { 4 } else { 3 };
            assert_no_results(&report, &ELIGIBLE[..eligible]);
        }
    }
    project.mode("damage");
    let report = project.run(&ci);
    error(&report, "cannot use the results");
    assert_no_results(&report, &ELIGIBLE[..3]);

    project.mode("remove");
    let report = project.run(&[]);
    error(&report, "no result for app::other writes");
    let missing = vec!["app::other writes".to_owned()];
    assert_eq!(differences(&report), [vec![], missing, vec![]]);
    assert_eq!(report["executed"], 3);
}

// @mara verifies REQ-EXECUTED-SET
// @mara verifies REQ-JSON
// @mara verifies ADR-RUN-REPORT
#[test]
fn a_run_that_nextest_rejects_names_every_planned_test_as_missing() {
    let project = collected(&[]);
    project.edit("{ 1 }", "{ 9 }");
    // Only `nextest run` reads this option, so the selection succeeds.
    let report = project.run(&["--", "--test-threads=0"]);
    assert_eq!(report["outcome"], "error", "{report}");
    assert_eq!(names(&report["tests"]), ["app::data reads"]);
    assert_no_results(&report, &["app::data reads"]);
    assert_eq!(project.take_ran(), [""; 0]);
}

// @mara verifies REQ-EXIT-STATUS
// @mara verifies REQ-READ-ONLY
// @mara verifies ADR-RUN-REPORT
#[test]
fn an_error_of_select_or_a_report_over_the_baseline_runs_nothing() {
    let project = collected(&[]);
    let conflict = ["--", "--profile", "conflict"];
    project.write("damaged.sqlite", "text");
    let damaged = ["--baseline", "../damaged.sqlite"];
    for (args, found, planned) in [
        (&conflict[..], "belongs to the baseline", &ELIGIBLE[..]),
        (&damaged, "not a Ripple baseline", &[]),
    ] {
        let report = project.run(args);
        assert_eq!(report["outcome"], "error", "{report}");
        assert!(reason(&report).contains(found), "{report}");
        // A plan exists only if there was a decision.
        if !planned.is_empty() {
            assert_no_results(&report, planned);
        }
    }
    project.edit("{ 1 }", "{ missing }");
    let output = project.untouched(&["select", "--json"]);
    let selected: Json = serde_json::from_slice(&output.stdout).unwrap();
    let report = project.run(&[]);
    assert_eq!(report["outcome"], "error");
    assert_same_selection(&report, &selected);
    assert!(reason(&report).contains("missing"), "{report}");
    assert_eq!(report["failure"]["previous_baseline"], "intact");
    assert_eq!(project.take_ran(), [""; 0]);
}

/// Nextest creates the directories on the way to its report, and its store before it lists tests.
// @mara verifies REQ-READ-ONLY
// @mara verifies ADR-RUN-REPORT
#[test]
fn nextest_creates_no_directory_in_the_place_of_a_baseline_file() {
    let project = collected(&[]);
    let report = |path: &str| format!("[profile.default.junit]\npath = \"{path}\"\n");
    let store = "[store]\ndir = \"target/ripple/baseline.sqlite-wal\"\n";
    for (config, name) in [
        (report("../../ripple/baseline.sqlite-wal/junit.xml"), "-wal"),
        (
            report("../../ripple/baseline.sqlite-shm/a/junit.xml"),
            "-shm",
        ),
        (
            report("../../ripple/baseline.sqlite.lock/junit.xml"),
            ".lock",
        ),
        // Nextest creates this directory too, although the report lies elsewhere.
        (
            report("../../ripple/baseline.sqlite-journal/../../junit.xml"),
            "-journal",
        ),
        (store.to_owned(), "-wal"),
        (format!("{store}{}", report("../../../junit.xml")), "-wal"),
    ] {
        project.write("ws/.config/nextest.toml", &config);
        let report = project.run(&[]);
        assert_eq!(report["outcome"], "error", "{report}");
        let name = format!("ripple/baseline.sqlite{name}, which belongs to the baseline");
        assert!(reason(&report).contains(&name), "{report}");
    }

    // This baseline fits, so the tests are listed for the selection.
    let elsewhere = [
        "collect",
        "--full",
        "--baseline",
        "target/other.sqlite",
        "--json",
    ];
    git(&project.root(), &["add", "."]);
    git(&project.root(), &["commit", "-q", "-m", "change"]);
    let output = project.command(RIPPLE, &elsewhere).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    fs::remove_file(project.base.join("profiled")).unwrap();
    let target = project.root().join("target");
    fs::copy(
        target.join("other.sqlite"),
        project.root().join(DEFAULT_PATH),
    )
    .unwrap();
    fs::remove_dir_all(target.join("ripple/baseline.sqlite-wal")).unwrap();
    project.take_ran();
    project.edit("{ 1 }", "{ 9 }");
    for command in ["select", "run"] {
        let output = project.untouched(&[command, "--json"]);
        let report: Json = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["outcome"], "error", "{report}");
        assert!(reason(&report).contains("baseline.sqlite-wal"), "{report}");
    }
    assert_eq!(project.take_ran(), [""; 0]);
}

/// The first listing builds the tests, so a build script can change what the second one reads.
// @mara verifies REQ-READ-ONLY
// @mara verifies ADR-RUN-REPORT
#[test]
fn a_build_cannot_lead_the_store_of_nextest_to_the_baseline() {
    let project = checkout();
    project.write("ws/app/build.rs", BUILD_SCRIPT);
    project.write("late.toml", "");
    git(&project.root(), &["add", "."]);
    git(&project.root(), &["commit", "-q", "-m", "change"]);
    let collect = project.command(RIPPLE, &["collect", "--full", "--json"]);
    let output = bounded(collect);
    assert!(output.status.success(), "{output:?}");
    fs::remove_file(project.base.join("profiled")).unwrap();
    project.take_ran();
    project.edit("{ 1 }", "{ 9 }");

    for command in ["select", "run"] {
        let config = "[store]\ndir = \"target/ripple/baseline.sqlite-wal\"\n\
                      [profile.default.junit]\npath = \"../../../junit.xml\"\n";
        project.write("late.toml", config);
        let output = project.untouched(&[command, "--json"]);
        let report: Json = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["outcome"], "error", "{report}");
        let name = "ripple/baseline.sqlite-wal, which belongs to the baseline";
        assert!(reason(&report).contains(name), "{report}");
        let used = fs::read_to_string(project.root().join(".config/nextest.toml")).unwrap();
        assert_eq!(used, config, "the build changed nothing");
        git(&project.root(), &["checkout", "-q", "--", ".config"]);
    }
    assert_eq!(project.take_ran(), [""; 0]);
}

/// Nextest creates the missing directory first, so the path then leads to what exists.
// @mara verifies REQ-EXECUTED-SET
// @mara verifies ADR-RUN-REPORT
#[test]
fn a_run_looks_for_a_pipe_where_nextest_will_write_the_report() {
    let project = collected(&[]);
    let store = project.root().join("target/nextest/default");
    fs::create_dir_all(store.join("directory")).unwrap();
    let made = Command::new("mkfifo").arg(store.join("pipe")).status();
    assert!(made.unwrap().success());
    for name in ["pipe", "directory"] {
        let config = format!("[profile.default.junit]\npath = \"missing/../{name}\"\n");
        project.write("ws/.config/nextest.toml", &config);
        let report = project.run(&[]);
        assert_eq!(report["outcome"], "error", "{report}");
        assert!(reason(&report).contains("not a regular file"), "{report}");
        assert!(!store.join("missing").exists());
    }
    assert_eq!(project.take_ran(), [""; 0]);
}

// @mara verifies REQ-EXECUTED-SET
// @mara verifies ADR-RUN-REPORT
#[test]
fn a_run_never_waits_for_a_pipe_in_the_place_of_the_report() {
    let mut project = checkout();
    project.wrap_cargo();
    let ci = ["--", "--profile", "ci"];
    let pipe = project.root().join("target/nextest/ci/junit.xml");
    fs::create_dir_all(pipe.parent().unwrap()).unwrap();
    let made = Command::new("mkfifo").arg(&pipe).status().unwrap();
    assert!(made.success());
    project.mode("");
    let report = project.run(&ci);
    assert_eq!(report["outcome"], "error", "{report}");
    assert!(reason(&report).contains("not a regular file"), "{report}");
    assert_no_results(&report, &ELIGIBLE[..3]);
    assert_eq!(project.take_ran(), [""; 0]);

    // The pipe appears while nextest runs.
    fs::remove_file(&pipe).unwrap();
    project.mode("pipe");
    let report = project.run(&ci);
    assert_eq!(report["outcome"], "error", "{report}");
    assert!(reason(&report).contains("not a regular file"), "{report}");

    // Nextest waits for a reader of the pipe until a signal stops it.
    fs::remove_file(&pipe).unwrap();
    project.mode("wait");
    let mut command = project.command(RIPPLE, &["run", "--json", "--", "--profile", "ci"]);
    let command = command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut ripple = command.spawn().unwrap();
    wait_until("nextest did not start", || {
        project.base.join("blocked").exists()
    });
    kill_process(Pid::from_child(&ripple), Signal::TERM).unwrap();
    wait_until("SIGTERM did not end the run", || {
        ripple.try_wait().unwrap().is_some()
    });
    let output = ripple.wait_with_output().unwrap();
    let report: Json = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(reason(&report), "SIGTERM stopped the run");
}

// @mara verifies REQ-EXECUTED-SET
// @mara verifies ADR-RUN-EVIDENCE
#[test]
fn a_caller_can_name_a_tool_configuration_like_that_of_ripple() {
    let project = checkout();
    project.write("tool.toml", "[profile.tool]\nretries = 1\n");
    project.write("other.toml", "");
    let file = |name: &str| project.base.join(name).display().to_string();
    let first = format!("ripple:{}", file("tool.toml"));
    let second = format!("ripple-1:{}", file("other.toml"));
    let option = "--tool-config-file";
    let args = ["--", "--profile", "tool", option, &first, option, &second];
    let report = project.run(&args);
    assert_eq!(report["outcome"], "success", "{report}");
    assert_eq!(report["executed"], 4);
    assert_eq!(project.take_ran(), ELIGIBLE);
}

// @mara verifies REQ-CONTEXT
// @mara verifies REQ-RUN-PLAN
// @mara verifies REQ-EXECUTED-SET
// @mara verifies REQ-READ-ONLY
// @mara verifies ADR-RUN-EVIDENCE
#[test]
fn a_caller_can_choose_another_report_for_each_run() {
    let project = collected(&[]);
    project.edit("{ 3 }", "{ 8 }");
    let option = format!(
        "--tool-config-file=runner:{}",
        project.base.join("tool.toml").display()
    );
    let args = ["--", &option];
    let configure = |report: &Path| {
        let text = format!("[profile.default.junit]\npath = '{}'\n", report.display());
        project.write("tool.toml", &text);
    };
    let selected = ["app::other reads", "app::other syncs"];
    for name in ["first.xml", "second.xml"] {
        let report = project.base.join(name);
        configure(&report);
        assert_eq!(project.run_selection(&args), selected);
        let text = fs::read_to_string(report).unwrap();
        assert_eq!(text.matches("<testcase ").count(), selected.len(), "{text}");
        for test in ["reads", "syncs"] {
            let case = format!("<testcase name=\"{test}\" classname=\"app::other\"");
            assert!(text.contains(&case), "{text}");
        }
    }

    // The baseline is still compatible, but the report must not replace it or be a directory.
    for (path, found) in [
        (project.root().join(DEFAULT_PATH), "belongs to the baseline"),
        (project.base.join("tmp"), "not a regular file"),
    ] {
        configure(&path);
        let report = project.run(&args);
        assert_eq!(report["selection"], "tests", "{report}");
        assert_eq!(report["outcome"], "error", "{report}");
        assert!(reason(&report).contains(found), "{report}");
        assert_no_results(&report, &selected);
        assert_eq!(project.take_ran(), [""; 0]);
    }
}

// @mara verifies ADR-RUN-REPORT
#[test]
fn an_interrupted_run_stops_its_tests_and_reports_an_error() {
    let mut project = checkout();
    project.mode("block app::data reads");
    let mut command = project.command(RIPPLE, &["run", "--json"]);
    let command = command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let ripple = command.spawn().unwrap();
    let blocked = project.base.join("blocked");
    wait_until("no test started", || blocked.exists());
    let test = fs::read_to_string(blocked).unwrap();
    kill_process(Pid::from_child(&ripple), Signal::TERM).unwrap();
    let output = ripple.wait_with_output().unwrap();
    let report: Json = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(report["outcome"], "error");
    assert_eq!(reason(&report), "SIGTERM stopped the run");
    assert_no_results(&report, &ELIGIBLE);
    assert!(!Path::new("/proc").join(test).exists());
    project.assert_no_temporary_files();
}

/// `COUNT` tests with long names, since nextest compares each test with each planned name. Each
/// records itself, and the first one records who can read the configuration of its nextest.
const MANY: &str = r#"fn main() {
    let args: Vec<_> = std::env::args().collect();
    if !args.iter().any(|arg| arg == "--list") {
        let scratch = std::path::PathBuf::from(std::env::var("SCRATCH").unwrap());
        let ran = std::fs::File::options().create(true).append(true).open(scratch.join("ran"));
        let name = std::env::var("NEXTEST_TEST_NAME").unwrap();
        let line = format!("{} {name}\n", std::env::var("NEXTEST_BINARY_ID").unwrap());
        std::io::Write::write_all(&mut ran.unwrap(), line.as_bytes()).unwrap();
        if name.starts_with("0000") {
            let nextest = std::os::unix::process::parent_id();
            let nextest = std::fs::read_to_string(format!("/proc/{nextest}/cmdline")).unwrap();
            let mut args = nextest.split('\0').skip_while(|arg| *arg != "--config-file");
            let file = std::path::Path::new(args.nth(1).unwrap());
            let mode = |path: &std::path::Path| {
                let permissions = std::fs::metadata(path).unwrap().permissions();
                std::os::unix::fs::PermissionsExt::mode(&permissions) & 0o777
            };
            let modes = format!("{:o} {:o}", mode(file.parent().unwrap()), mode(file));
            std::fs::write(scratch.join("modes"), modes).unwrap();
        }
        if app::write() == 9 && name.starts_with("0000") {
            std::process::exit(1);
        }
    } else if !args.iter().any(|arg| arg == "--ignored") {
        for index in 0..COUNT {
            println!("{index:04}{}: test", "m".repeat(2000));
        }
    }
}
"#;

/// The names of these tests, as each records itself.
fn many(count: usize) -> Vec<String> {
    let names = (0..count).map(|index| format!("app::many {index:04}{}", "m".repeat(2000)));
    names.collect()
}

/// A checkout with these tests and this nextest configuration.
fn checkout_with_many(count: usize, config: &str) -> Project {
    let project = checkout();
    let manifest = format!("{MANIFEST}\n[[test]]\nname = \"many\"\nharness = false\n");
    project.write("ws/app/Cargo.toml", &manifest);
    let tests = MANY.replace("COUNT", &count.to_string());
    project.write("ws/app/tests/many.rs", &tests);
    project.write("ws/.config/nextest.toml", config);
    git(&project.root(), &["add", "."]);
    git(&project.root(), &["commit", "-q", "-m", "many"]);
    project
}

/// All names together exceed what Linux accepts for the arguments of one command. Also returns the
/// tests that the `ci` profile leaves eligible.
fn large_checkout() -> (Project, Vec<String>) {
    // The filter for this platform takes precedence over the plain one of the profile.
    let config = format!(
        "{NEXTEST}\n[[profile.ci.overrides]]\nplatform = \"cfg(unix)\"\n\
         default-filter = \"not test(writes)\"\n"
    );
    let project = checkout_with_many(1100, &config);
    let mut eligible = many(1100);
    eligible.extend(ELIGIBLE[..3].iter().map(|&test| test.to_owned()));
    eligible.sort();
    (project, eligible)
}

// @mara verifies REQ-RUN-PLAN
// @mara verifies REQ-EXECUTED-SET
// @mara verifies ADR-EXACT-EXECUTION
// @mara verifies ADR-TWO-INVENTORIES
#[test]
fn a_full_suite_above_the_argument_limit_runs_exactly() {
    let (project, eligible) = large_checkout();
    // Nextest accepts this option only once.
    let config = ["--config-file", ".config/nextest.toml"];
    let report = project.run(&[&["--", "--profile", "ci"], &config[..]].concat());
    let reason = &report["failure"]["reason"];
    assert_eq!(report["outcome"], "success", "{reason}");
    assert_eq!(report["executed"], eligible.len());
    // The names are too long for the message of `assert_eq`.
    assert!(project.take_ran() == eligible, "other tests ran");
}

// @mara verifies REQ-RUN-PLAN
// @mara verifies REQ-EXECUTED-SET
// @mara verifies ADR-EXACT-EXECUTION
// @mara verifies ADR-TWO-INVENTORIES
#[test]
fn a_collection_and_a_selection_above_the_argument_limit_run_exactly() {
    let (project, mut eligible) = large_checkout();
    let report = project.collect(&["--full", "--json", "--", "--profile", "ci"]);
    assert_eq!(report["outcome"], "success", "{}", report["failure"]);
    assert!(project.take_ran() == eligible, "other tests ran");

    // Only the tests of one binary ran this function.
    project.edit("{ 2 }", "{ 4 }");
    git(&project.root(), &["commit", "-qam", "edit"]);
    eligible.retain(|test| test.starts_with("app::many "));
    let report = project.collect(&["--diff", "--json", "--", "--profile", "ci"]);
    assert_eq!(report["outcome"], "success", "{}", report["failure"]);
    assert!(project.take_ran() == eligible, "other tests ran");

    // One of them now fails.
    project.edit("{ 4 }", "{ 9 }");
    let report = project.run(&["--", "--profile", "ci", "--no-fail-fast"]);
    assert_eq!(report["selection"], "tests");
    assert_eq!(report["outcome"], "tests-failed");
    let failed = vec![eligible[0].clone()];
    assert!(
        differences(&report) == [failed, vec![], vec![]],
        "other results"
    );
    assert!(project.take_ran() == eligible, "other tests ran");
}

// @mara verifies REQ-EXECUTED-SET
// @mara verifies ADR-EXACT-EXECUTION
// @mara verifies ADR-TWO-INVENTORIES
#[test]
fn a_large_plan_restricts_the_profile_that_nextest_picks_under_miri() {
    let config = |filter: &str| {
        format!(
            "[profile.default-miri.junit]\npath = \"junit.xml\"\n\n\
             [[profile.default-miri.overrides]]\nplatform = \"cfg(unix)\"\n\
             default-filter = \"{filter}\"\n"
        )
    };
    let mut project = checkout_with_many(60, &config("all()"));
    let sysroot = project.base.join("sysroot").into();
    project.environment.insert("MIRI_SYSROOT".into(), sysroot);
    let planned = ["-E", "binary(many)"];

    let report = project.run(&[&["--"], &planned[..]].concat());
    assert!(project.take_ran() == many(60), "other tests ran");
    assert_eq!(report["outcome"], "success", "{}", report["failure"]);
    let report = project.collect(&[&["--full", "--json", "--"], &planned[..]].concat());
    assert!(project.take_ran() == many(60), "other tests ran");
    assert_eq!(report["outcome"], "success", "{}", report["failure"]);

    // The filter of the profile can also exclude the plan.
    project.write("ws/.config/nextest.toml", &config("none()"));
    let args = [&["--", "--ignore-default-filter"], &planned[..]].concat();
    let report = project.run(&args);
    assert!(project.take_ran() == many(60), "other tests ran");
    assert_eq!(report["outcome"], "success", "{}", report["failure"]);
}

// @mara verifies REQ-EXECUTED-SET
// @mara verifies ADR-EXACT-EXECUTION
// @mara verifies ADR-TWO-INVENTORIES
#[test]
fn a_large_plan_runs_under_a_profile_that_looks_like_an_option() {
    let config = "[profile.-ci]\ndefault-filter = \"binary(many)\"\n";
    let mut project = checkout_with_many(60, config);
    for option in [&["--", "--profile=-ci"][..], &[]] {
        if option.is_empty() {
            let name = "NEXTEST_PROFILE".into();
            project.environment.insert(name, "-ci".into());
        }
        // Without a baseline, the plan is the full suite.
        let report = project.run(&[&["--baseline", "none.sqlite"], option].concat());
        assert_eq!(report["outcome"], "success", "{}", report["failure"]);
        assert!(project.take_ran() == many(60), "other tests ran");
        let report = project.collect(&[&["--full", "--json"], option].concat());
        assert_eq!(report["outcome"], "success", "{}", report["failure"]);
        assert!(project.take_ran() == many(60), "other tests ran");
    }
}

/// Cargo accepts such a value only in the argument of its option.
// @mara verifies REQ-RUN-PLAN
// @mara verifies REQ-EXECUTED-SET
#[test]
fn paths_that_look_like_options_reach_every_command() {
    let project = checkout();
    let root = project.root();
    std::os::unix::fs::symlink(".", root.join("-ws")).unwrap();
    project.write("ws/-cargo.toml", "[env]\nFROM_CONFIG = \"1\"\n");
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", "paths"]);
    for option in [
        "--manifest-path=-ws/Cargo.toml",
        "--config=-cargo.toml",
        "--target-dir=-target",
    ] {
        let report = project.collect(&["--full", "--json", "--", option]);
        assert_eq!(report["outcome"], "success", "{option}: {report}");
        assert_eq!(project.take_ran(), ELIGIBLE, "{option}");
        let report = project.run(&["--baseline", "none.sqlite", "--", option]);
        assert_eq!(report["outcome"], "success", "{option}: {report}");
        assert_eq!(project.take_ran(), ELIGIBLE, "{option}");
    }
}

// @mara verifies ADR-TWO-INVENTORIES
#[test]
fn a_large_plan_keeps_the_order_of_setup_scripts() {
    let config = r#"experimental = ["setup-scripts"]

[scripts.setup.zprepare]
command = "sh -c 'echo zprepare >> \"$SCRATCH/scripts\"; echo PREPARED=1 >> \"$NEXTEST_ENV\"'"

[scripts.setup.aconsume]
command = "sh -c 'echo aconsume >> \"$SCRATCH/scripts\"; grep -q zprepare \"$SCRATCH/scripts\"'"

[[profile.default.scripts]]
filter = "all()"
setup = ["zprepare", "aconsume"]
"#;
    let project = checkout_with_many(60, config);
    let scripts = || {
        let file = project.base.join("scripts");
        let order = fs::read_to_string(&file).unwrap();
        fs::remove_file(file).unwrap();
        order
    };
    let planned = ["-E", "binary(many)"];

    let report = project.run(&[&["--"], &planned[..]].concat());
    assert_eq!(scripts(), "zprepare\naconsume\n");
    assert_eq!(report["outcome"], "success", "{}", report["failure"]);
    let report = project.collect(&[&["--full", "--json", "--"], &planned[..]].concat());
    assert_eq!(scripts(), "zprepare\naconsume\n");
    assert_eq!(report["outcome"], "success", "{}", report["failure"]);
}

// @mara verifies ADR-TWO-INVENTORIES
#[test]
fn only_the_owner_can_read_the_configuration_of_a_large_plan() {
    let project = checkout_with_many(60, NEXTEST);
    let modes = || {
        let file = project.base.join("modes");
        let modes = fs::read_to_string(&file).unwrap();
        fs::remove_file(file).unwrap();
        modes
    };
    project.run(&[]);
    assert_eq!(modes(), "700 600");
    project.collect(&["--full", "--json"]);
    assert_eq!(modes(), "700 600");
}

/// The checks read the user's configuration, and nextest reads Ripple's copy of it.
// @mara verifies REQ-READ-ONLY
// @mara verifies ADR-RUN-REPORT
// @mara verifies ADR-COLLECT-REPORT
#[test]
fn a_large_plan_keeps_the_report_away_from_the_baseline_and_from_pipes() {
    let project = checkout_with_many(60, NEXTEST);
    let root = project.root();
    let options = ["--full", "--json"];
    assert_eq!(project.collect(&options)["outcome"], "success");
    project.take_ran();
    let store = root.join(DEFAULT_PATH);
    let before = listing(store.parent().unwrap());
    let made = Command::new("mkfifo")
        .arg(project.base.join("pipe"))
        .status();
    assert!(made.unwrap().success());

    let report = |path: &str| format!("[profile.default.junit]\npath = \"{path}\"\n");
    let side_file = "belongs to the baseline";
    for (config, found) in [
        (
            report("../../ripple/baseline.sqlite-wal/junit.xml"),
            side_file,
        ),
        (
            "[store]\ndir = \"target/ripple/baseline.sqlite-wal\"\n".into(),
            side_file,
        ),
        (report("../../../../pipe"), "not a regular file"),
        (report("missing/../../../../../pipe"), "not a regular file"),
    ] {
        project.write("ws/.config/nextest.toml", &config);
        git(&root, &["commit", "-qam", "report"]);
        let ran = project.run(&[]);
        assert_eq!(ran["outcome"], "error");
        assert_eq!(ran["missing"].as_array().unwrap().len(), 64);
        let collected = project.collect(&options);
        assert_eq!(collected["cause"], "conflicting-report", "{collected}");
        for refused in [&ran, &collected] {
            assert!(reason(refused).contains(found), "{}", refused["failure"]);
        }
        assert_eq!(before, listing(store.parent().unwrap()));
    }
    assert_eq!(project.take_ran(), [""; 0]);
}

// @mara verifies ADR-RUN-EVIDENCE
// @mara verifies ADR-TWO-INVENTORIES
#[test]
fn a_large_plan_keeps_a_tool_configuration_named_like_that_of_ripple() {
    let project = checkout_with_many(60, NEXTEST);
    project.write("tool.toml", "[profile.tool]\nretries = 1\n");
    let tool = format!("ripple:{}", project.base.join("tool.toml").display());
    let suite = ["--", "--profile", "tool", "--tool-config-file", &tool];
    let report = project.run(&suite);
    assert_eq!(report["outcome"], "success", "{}", report["failure"]);
    assert_eq!(report["executed"], 64);
    let report = project.collect(&[&["--full", "--json"], &suite[..]].concat());
    assert_eq!(report["outcome"], "success", "{}", report["failure"]);
}
