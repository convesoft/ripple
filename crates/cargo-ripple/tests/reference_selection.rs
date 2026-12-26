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
    known_miss: Option<KnownMiss>,
}

/// An open bug, with exactly the failing tests that `select` leaves out because of it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KnownMiss {
    issue: String,
    tests: Tests,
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
            // Nextest reports each setup script as a suite with one case.
            if suite.name.as_str().starts_with("@setup-script:") {
                continue;
            }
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

/// The name in the copy of a file in `DATA`. The head of corpus.toml gives the reasons.
fn copied_name(stored: &str) -> String {
    match stored.strip_suffix(".rs.txt") {
        Some(stem) => format!("{stem}.rs"),
        None if stored == "manifest.toml" => "Cargo.toml".to_owned(),
        None => stored.to_owned(),
    }
}

/// Copy a directory. A symbolic link stays one and leads to the copied name.
fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        let target = to.join(copied_name(entry.file_name().to_str().unwrap()));
        let kind = entry.file_type().unwrap();
        if kind.is_dir() {
            copy(&path, &target);
        } else if kind.is_symlink() {
            let link = fs::read_link(&path).unwrap();
            symlink(copied_name(link.to_str().unwrap()), target).unwrap();
        } else {
            fs::copy(path, target).unwrap();
        }
    }
}

/// A copy of one workspace in a disposable directory, with a baseline. The `controlled` variables
/// are set only by an edit, whatever the caller's environment holds.
fn collected(workspace: &str, controlled: &BTreeSet<&str>) -> Project {
    let mut project = Project::new();
    project
        .environment
        .retain(|name, _| !name.to_str().is_some_and(|name| controlled.contains(name)));
    let root = project.root();
    copy(&Path::new(DATA).join(workspace), &root);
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
    problems: Vec<String>,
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
    let names = |tests: &Tests| Vec::from_iter(tests.iter().map(String::as_str)).join(", ");
    let name = &edit.name;
    let none = Tests::new();
    let known = edit.known_miss.as_ref();
    let recorded = known.map_or(&none, |known| &known.tests);
    let (new, stale) = (&omitted - recorded, recorded - &omitted);
    let mut problems = Vec::new();
    if failed.is_empty() {
        problems.push("no test fails in the full run, so the edit proves nothing".to_owned());
    }
    if !new.is_empty() {
        let new = names(&new);
        problems.push(format!("`select` leaves out tests that fail: {new}"));
    }
    if !stale.is_empty() {
        let stale = names(&stale);
        problems.push(format!(
            "`known-miss` lists tests that are selected now or do not fail: {stale}. Remove them, \
             or the whole key if no test is left"
        ));
    }
    let verdict = match known {
        _ if failed.is_empty() => "no failure".to_owned(),
        _ if !new.is_empty() => format!("MISS of {}", names(&new)),
        _ if !stale.is_empty() => "stale known miss".to_owned(),
        Some(KnownMiss { issue, .. }) => format!("known miss of {}, {issue}", names(&omitted)),
        None => "ok".to_owned(),
    };
    let failing = failed.len();
    Row {
        text: format!("| {name} | {failing} | {count} | {total} | {outcome} | {verdict} |"),
        problems: problems
            .iter()
            .map(|problem| format!("{name}: {problem}"))
            .collect(),
    }
}

/// Check these edits of one workspace, each from the same state.
fn rows(workspace: &str, edits: &[&Edit], controlled: &BTreeSet<&str>) -> Vec<Row> {
    let project = collected(workspace, controlled);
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
    for edit in &edits {
        let empty = |known: &KnownMiss| known.tests.is_empty();
        let name = &edit.name;
        assert!(
            !edit.known_miss.as_ref().is_some_and(empty),
            "{name}: `known-miss` lists no test"
        );
    }
    let variables = edits.iter().flat_map(|edit| edit.environment.keys());
    let controlled: BTreeSet<_> = variables.map(String::as_str).collect();
    let mut workspaces = BTreeMap::<_, Vec<_>>::new();
    for edit in &edits {
        let edits = workspaces.entry(edit.workspace.as_str()).or_default();
        edits.push(edit);
    }
    assert!(!workspaces.is_empty());

    let rows: Vec<_> = thread::scope(|scope| {
        let controlled = &controlled;
        let start = |(workspace, edits): (_, Vec<_>)| {
            scope.spawn(move || rows(workspace, &edits, controlled))
        };
        let running: Vec<_> = workspaces.into_iter().map(start).collect();
        let rows = running.into_iter().flat_map(|rows| rows.join().unwrap());
        rows.collect()
    });
    println!("| Edit | Failing | Selected | Total | Outcome | Verdict |");
    println!("| --- | --- | --- | --- | --- | --- |");
    rows.iter().for_each(|row| println!("{}", row.text));
    let problems: Vec<_> = rows.into_iter().flat_map(|row| row.problems).collect();
    assert!(problems.is_empty(), "\n{}", problems.join("\n"));
}
