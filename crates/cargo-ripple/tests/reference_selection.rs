//! Compares selections with an answer that does not come from Ripple: the tests that fail in a full
//! run of nextest. Each edit of `reference_selection/corpus.toml` is applied to a workspace with a
//! collected baseline, and `cargo ripple select` must name every test that then fails.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::thread;

use quick_junit::{Report, TestCaseStatus};
use serde::Deserialize;
use serde_json::Value as Json;

mod common;
use common::{git, write};
#[path = "common/project.rs"]
mod project;
use project::Project;

const DATA: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/reference_selection");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Corpus {
    edit: Vec<Edit>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct Edit {
    name: String,
    workspace: String,
    file: Option<PathBuf>,
    replace: Option<String>,
    with: Option<String>,
    write: Option<String>,
    link: Option<PathBuf>,
    #[serde(default)]
    environment: BTreeMap<String, String>,
    known_miss: Option<String>,
}

impl Edit {
    fn apply(&self, root: &Path) {
        let Self {
            name,
            file,
            replace,
            with,
            write: new,
            link,
            environment,
            ..
        } = self;
        let path = file.as_ref().map(|file| root.join(file));
        match (path, replace, with, new, link, environment.is_empty()) {
            (Some(path), Some(before), Some(after), None, None, true) => {
                let text = fs::read_to_string(&path).unwrap();
                assert_eq!(text.matches(before).count(), 1, "{name}: text to replace");
                fs::write(path, text.replace(before, after)).unwrap();
            }
            (Some(path), None, None, Some(text), None, true) => {
                assert!(!path.exists(), "{name}: the file exists");
                write(root, path, text);
            }
            (Some(path), None, None, None, Some(target), true) => {
                fs::remove_file(&path).unwrap();
                symlink(target, &path).unwrap();
            }
            (None, None, None, None, None, false) => {}
            _ => panic!("{name}: give one change, as the head of corpus.toml describes"),
        }
    }
}

/// Each test is `<nextest binary ID> <name>`.
type Tests = BTreeSet<String>;

struct FullRun {
    failed: Tests,
    total: usize,
}

impl Project {
    fn root(&self) -> PathBuf {
        self.base.join("ws")
    }

    fn run(&self, program: &str, args: &[&str], edit: Option<&Edit>) -> Output {
        Command::new(program)
            .args(args)
            .current_dir(self.root())
            .env_clear()
            .envs(&self.environment)
            .envs(edit.iter().flat_map(|edit| &edit.environment))
            .output()
            .unwrap()
    }

    /// The selected tests, or `None` if Ripple asks for the full suite.
    fn select(&self, edit: Option<&Edit>) -> Option<Tests> {
        let ripple = env!("CARGO_BIN_EXE_cargo-ripple");
        let output = self.run(ripple, &["ripple", "select", "--json"], edit);
        assert!(matches!(output.status.code(), Some(0 | 4)), "{output:?}");
        let report: Json = serde_json::from_slice(&output.stdout).unwrap();
        if report["selection"] == "full-suite" {
            return None;
        }
        let test = |test: &Json| {
            let field = |name: &str| test[name].as_str().unwrap().to_owned();
            format!("{} {}", field("binary"), field("test"))
        };
        Some(
            report["tests"]
                .as_array()
                .unwrap()
                .iter()
                .map(test)
                .collect(),
        )
    }

    /// Ripple takes no part in this run.
    fn full_run(&self, edit: Option<&Edit>) -> FullRun {
        let report = self.root().join("target/nextest/default/junit.xml");
        drop(fs::remove_file(&report));
        let config = format!("reference:{}/junit.toml", self.base.display());
        let args = ["nextest", "run", "--workspace", "--no-fail-fast"];
        let args = [&args[..], &["--tool-config-file", &config]].concat();
        let output = self.run("cargo", &args, edit);
        // 100 means that tests failed. A failed build has another status.
        assert!(
            matches!(output.status.code(), Some(0 | 100)),
            "the workspace does not build:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let report = Report::deserialize_from_str(&fs::read_to_string(report).unwrap()).unwrap();
        let mut run = FullRun {
            failed: Tests::new(),
            total: 0,
        };
        for suite in &report.test_suites {
            for case in &suite.test_cases {
                run.total += 1;
                if !matches!(case.status, TestCaseStatus::Success { .. }) {
                    run.failed
                        .insert(format!("{} {}", suite.name.as_str(), case.name.as_str()));
                }
            }
        }
        assert_eq!(output.status.success(), run.failed.is_empty(), "{output:?}");
        run
    }

    fn assert_unchanged(&self) {
        assert_eq!(self.select(None), Some(Tests::new()), "nothing changed");
        assert_eq!(self.full_run(None).failed, Tests::new(), "nothing changed");
    }
}

/// A copy of one workspace in a disposable directory, with a baseline.
fn collected(workspace: &str) -> Project {
    let project = Project::new();
    let root = project.root();
    // Keeps the symbolic links.
    let mut copy = Command::new("cp");
    copy.args(["-RP", &format!("{DATA}/{workspace}")])
        .arg(&root);
    assert!(copy.status().unwrap().success());
    for directory in fs::read_dir(root.join("crates")).unwrap() {
        let directory = directory.unwrap().path();
        fs::rename(
            directory.join("manifest.toml"),
            directory.join("Cargo.toml"),
        )
        .unwrap();
    }
    fs::rename(root.join("manifest.toml"), root.join("Cargo.toml")).unwrap();
    project.write("ws/.gitignore", "/target/\n/Cargo.lock\n");
    project.write(
        "junit.toml",
        "[profile.default.junit]\npath = \"junit.xml\"\n",
    );
    git(&root, &["init", "-q"]);
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", "start"]);
    let ripple = env!("CARGO_BIN_EXE_cargo-ripple");
    let output = project.run(ripple, &["ripple", "collect", "--full"], None);
    assert!(output.status.success(), "{output:?}");
    project
}

struct Row {
    text: String,
    /// What is wrong with the edit.
    problem: Option<String>,
}

fn check(project: &Project, edit: &Edit) -> Row {
    let root = project.root();
    // Cargo can keep a program after a link leads elsewhere. Only a new build shows the failures.
    let forget_build = || {
        if edit.link.is_some() {
            fs::remove_dir_all(root.join("target/debug")).unwrap();
        }
    };
    edit.apply(&root);
    let selected = project.select(Some(edit));
    forget_build();
    let FullRun { failed, total } = project.full_run(Some(edit));
    git(&root, &["checkout", "-q", "--", "."]);
    git(&root, &["clean", "-dfq"]);
    forget_build();

    let (count, outcome) = match &selected {
        Some(selected) => (selected.len(), "tests"),
        None => (total, "full-suite"),
    };
    let omitted = selected.map_or_else(Tests::new, |selected| &failed - &selected);
    let names = Vec::from_iter(omitted).join(", ");
    let name = &edit.name;
    let (verdict, problem) = match &edit.known_miss {
        _ if failed.is_empty() => {
            let problem = "no test fails in the full run, so the edit proves nothing";
            ("no failure".into(), Some(problem.into()))
        }
        None if names.is_empty() => ("ok".into(), None),
        None => {
            let problem = format!("`select` leaves out tests that fail: {names}");
            ("MISS".into(), Some(problem))
        }
        Some(issue) if names.is_empty() => {
            let problem = format!(
                "`select` now names every test that fails. Remove `known-miss = \"{issue}\"`"
            );
            ("passes now".into(), Some(problem))
        }
        Some(issue) => (format!("known miss of {names}, {issue}"), None),
    };
    let failing = failed.len();
    Row {
        text: format!("| {name} | {failing} | {count} | {total} | {outcome} | {verdict} |"),
        problem: problem.map(|problem| format!("{name}: {problem}")),
    }
}

/// Check these edits of one workspace, each from the same state.
fn rows(workspace: &str, edits: &[&Edit]) -> Vec<Row> {
    let project = collected(workspace);
    project.assert_unchanged();
    let rows = edits.iter().map(|edit| check(&project, edit)).collect();
    // Shows that no edit left something behind for the next one.
    project.assert_unchanged();
    rows
}

// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies REQ-ITEM-CHANGES
// @mara verifies REQ-UNCERTAIN-CHANGES
#[test]
fn every_test_that_an_edit_breaks_is_selected() {
    let corpus = fs::read_to_string(format!("{DATA}/corpus.toml")).unwrap();
    let Corpus { edit: edits } = toml::from_str(&corpus).unwrap();
    let names: BTreeSet<_> = edits.iter().map(|edit| &edit.name).collect();
    assert_eq!(names.len(), edits.len(), "two edits have one name");
    let mut workspaces = BTreeMap::<_, Vec<_>>::new();
    for edit in &edits {
        let edits = workspaces.entry(edit.workspace.as_str()).or_default();
        edits.push(edit);
    }
    assert!(!workspaces.is_empty());

    let rows: Vec<_> = thread::scope(|scope| {
        let start = |(workspace, edits): (_, Vec<_>)| scope.spawn(move || rows(workspace, &edits));
        let running: Vec<_> = workspaces.into_iter().map(start).collect();
        let rows = running.into_iter().flat_map(|rows| rows.join().unwrap());
        rows.collect()
    });
    println!("| Edit | Failing | Selected | Total | Outcome | Verdict |");
    println!("| --- | --- | --- | --- | --- | --- |");
    rows.iter().for_each(|row| println!("{}", row.text));
    let problems: Vec<_> = rows.into_iter().filter_map(|row| row.problem).collect();
    assert!(problems.is_empty(), "\n{}", problems.join("\n"));
}
