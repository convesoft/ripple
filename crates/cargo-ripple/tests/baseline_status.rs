//! Runs `cargo ripple status` on published baselines. Every run goes through a `cargo` and a
//! `rustc` that refuse to build or list tests, and leaves the baseline's directory untouched.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fs::{self, Permissions};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;

use cargo_ripple::PackageName;
use cargo_ripple::baseline::store::{DEFAULT_PATH, publish};
use cargo_ripple::baseline::{
    Baseline, BuildScripts, Context, Gap, Gaps, Hits, InputName, Refresh, Revision, TestCoverage,
    TestEvidence, Value,
};
use cargo_ripple::build::ArtifactId;
use cargo_ripple::config::Workspace;
use cargo_ripple::items::workspace::{PathBase, WorkspaceSnapshot};
use cargo_ripple::nextest::{Nextest, TestBinaryId, TestId};
use rusqlite::Connection;
use serde_json::{Value as Json, json};
use tempfile::TempDir;

mod common;
use common::{git, write};
#[path = "common/listing.rs"]
mod listing;
use listing::listing;

/// `O_NONBLOCK` on x86-64 and ARM64 Linux.
const NONBLOCK: i32 = 0o4000;

const RIPPLE: &str = env!("CARGO_BIN_EXE_cargo-ripple");

/// Refuses and records every call except the ones that only read.
const CARGO: &str = r#"#!/bin/sh
case "$*" in
    "metadata --no-deps "* | "-Zunstable-options config get "* | "nextest --version" | "-V") ;;
    *) echo "cargo $*" >> "$REFUSED"; exit 97 ;;
esac
PATH="$REAL_PATH" exec cargo "$@"
"#;
const RUSTC: &str = r#"#!/bin/sh
[ "$*" = "-vV" ] || { echo "rustc $*" >> "$REFUSED"; exit 97; }
PATH="$REAL_PATH" exec rustc "$@"
"#;

const MANIFEST: &str = r#"
[package]
name = "app"
version = "0.1.0"
edition = "2024"

[features]
slow = []

[package.metadata.ripple]
version = 1
environment = ["DECLARED"]
runtime = ["solver", "data/table.bin"]
"#;

struct Project {
    /// Holds `ws`, the workspace, and `bin`, which comes first on `PATH`.
    dir: TempDir,
    variables: BTreeMap<OsString, Option<OsString>>,
}

fn program(path: PathBuf, text: &str) {
    write(Path::new("/"), &path, text);
    fs::set_permissions(path, Permissions::from_mode(0o755)).unwrap();
}

fn commit(directory: &Path, message: &str) -> Revision {
    git(directory, &["add", "."]);
    git(directory, &["commit", "-q", "--allow-empty", "-m", message]);
    Revision::new(&git(directory, &["rev-parse", "HEAD"])).unwrap()
}

impl Project {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("ws");
        write(&root, "Cargo.toml", MANIFEST);
        write(&root, "Cargo.lock", "version = 4\n");
        write(&root, "src/lib.rs", "#[test] fn passes() {}\n");
        write(&root, "data/table.bin", "1");
        write(&root, ".gitignore", "target/\n");
        write(
            &root,
            ".config/nextest.toml",
            "[profile.default]\ntest-threads = 2\nretries = 1\n",
        );
        git(&root, &["init", "-q"]);
        commit(&root, "base");
        let bin = dir.path().join("bin");
        program(bin.join("cargo"), CARGO);
        program(bin.join("rustc"), RUSTC);
        program(bin.join("solver"), "#!/bin/sh\n");

        // The outer nextest and Cargo describe this package in the inherited environment.
        let mut variables: BTreeMap<_, _> = std::env::vars_os()
            .filter(|(name, _)| {
                let name = name.to_string_lossy();
                let kept = name == "CARGO_HOME";
                let outer = ["NEXTEST", "CARGO", "RUSTFLAGS", "RUSTC"];
                !kept && outer.iter().any(|prefix| name.starts_with(prefix))
            })
            .map(|(name, _)| (name, None))
            .collect();
        let real = std::env::var_os("PATH").unwrap();
        let path = [bin].into_iter().chain(std::env::split_paths(&real));
        let path = std::env::join_paths(path).unwrap();
        let refused = dir.path().join("refused").into_os_string();
        for (name, value) in [("PATH", path), ("REAL_PATH", real), ("REFUSED", refused)] {
            variables.insert(name.into(), Some(value));
        }
        variables.insert("DECLARED".into(), Some("a secret".into()));
        Self { dir, variables }
    }

    fn root(&self) -> PathBuf {
        self.dir.path().join("ws")
    }

    fn set(&mut self, name: &str, value: Option<&str>) -> Option<OsString> {
        let value = value.map(OsString::from);
        self.variables.insert(name.into(), value).flatten()
    }

    /// The context that the executable records, although this test is another program.
    fn context(&self, directory: &Path, args: &[&str]) -> Context {
        let nextest = Nextest {
            working_directory: directory.into(),
            environment: self.variables.clone(),
            common_args: args.iter().map(Into::into).collect(),
            filter_args: vec![],
        };
        let workspace = Workspace::read(&nextest).unwrap();
        let base = PathBase::of(&workspace.root).unwrap();
        let mut context =
            Context::current(&nextest, &workspace, &base.root, &BTreeSet::new()).unwrap();
        let build = Value::digest_of(fs::read(RIPPLE).unwrap());
        let own = context.0.insert(InputName::CollectorBuild, build.clone());
        assert_ne!(own, Some(build));
        context
    }

    /// Publish a baseline of the workspace at `directory` in its usual place.
    fn publish(&self, directory: &Path, revision: Option<Revision>) -> String {
        let baseline = baseline(directory, self.context(directory, &[]), revision);
        let file = directory.join(DEFAULT_PATH);
        publish(&file, &baseline, None).unwrap().to_string()
    }

    /// The inputs that differ between a baseline of the root for `args` and a later `change`.
    /// The change returns the arguments of the new request.
    fn reasons_after<const N: usize>(
        &mut self,
        args: &[&str],
        change: impl FnOnce(&mut Self) -> [&'static str; N],
    ) -> Vec<String> {
        let root = self.root();
        let baseline = baseline(&root, self.context(&root, args), None);
        // Start without the baseline of an earlier call.
        let file = root.join(DEFAULT_PATH);
        let _ = fs::remove_file(&file);
        publish(&file, &baseline, None).unwrap();
        let unchanged = [&["--"], args].concat();
        assert_eq!(self.reasons(&unchanged), [""; 0]);
        let args = change(self);
        self.reasons(&[&["--"], &args[..]].concat())
    }

    fn command(&self, program: &str, directory: &Path) -> Command {
        let mut command = Command::new(program);
        command.current_dir(directory);
        for (name, value) in &self.variables {
            match value {
                Some(value) => command.env(name, value),
                None => command.env_remove(name),
            };
        }
        command
    }

    /// The file that `status` must inspect. The real Cargo finds the workspace.
    fn inspected(&self, directory: &Path, args: &[&str]) -> PathBuf {
        let value = |name: &str| {
            let at = args.iter().position(|arg| arg.starts_with(name))?;
            let joined = args[at].strip_prefix(name)?.strip_prefix('=');
            Some(joined.unwrap_or_else(|| args[at + 1]))
        };
        if let Some(file) = value("--baseline") {
            return directory.join(file);
        }
        let mut command = self.command("cargo", directory);
        command.env(
            "PATH",
            self.variables[OsStr::new("REAL_PATH")].as_ref().unwrap(),
        );
        command.args(["locate-project", "--workspace", "--message-format=plain"]);
        if let Some(manifest) = value("--manifest-path") {
            command.args(["--manifest-path", manifest]);
        }
        let output = command.output().unwrap();
        assert!(output.status.success(), "{output:?}");
        let manifest = PathBuf::from(String::from_utf8(output.stdout).unwrap().trim());
        manifest.parent().unwrap().join(DEFAULT_PATH)
    }

    /// Inspect the workspace around `directory` and return the report. The directory of the
    /// baseline must stay as it was.
    fn status(&self, directory: &Path, args: &[&str]) -> Json {
        let file = self.inspected(directory, args);
        let store = file.parent().unwrap();
        let before = listing(store);
        let mut command = self.command(RIPPLE, directory);
        command.args(["ripple", "status", "--json"]).args(args);
        let output = command.output().unwrap();
        assert_eq!(before, listing(store));
        let refused = fs::read_to_string(self.dir.path().join("refused"));
        assert!(refused.is_err(), "{refused:?}");
        assert!(!directory.join("target/debug").exists());

        let report: Json = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(
            (&report["report"], &report["version"]),
            (&json!("status"), &json!(1))
        );
        let status = if report["outcome"] == "success" { 0 } else { 1 };
        assert_eq!(output.status.code(), Some(status), "{report}");
        assert_eq!(report["failure"].is_null(), status == 0, "{report}");
        if !report["state"].is_null() {
            assert_eq!(report["baseline"], json!(file));
        }
        report
    }

    /// The names of the inputs that make the baseline incompatible.
    fn reasons(&self, args: &[&str]) -> Vec<String> {
        named(&self.status(&self.root(), args))
    }
}

/// The inputs in the reasons of a report. Each reason must explain its two values.
fn named(report: &Json) -> Vec<String> {
    let Some(reasons) = report["reasons"].as_array() else {
        assert_eq!(report["state"], "usable", "{report}");
        return vec![];
    };
    assert_eq!(report["state"], "incompatible");
    assert!(!reasons.is_empty());
    for reason in reasons {
        assert_ne!(reason["baseline"], reason["current"]);
        let input = reason["input"].as_str().unwrap();
        let explanation = reason["explanation"].as_str().unwrap();
        assert!(explanation.contains(input), "{explanation}");
        for side in ["baseline", "current"] {
            if let Some(value) = reason[side].as_str() {
                assert!(explanation.contains(value), "{explanation}");
            }
        }
    }
    reasons
        .iter()
        .map(|reason| text(&reason["input"]))
        .collect()
}

fn text(value: &Json) -> String {
    value.as_str().unwrap().to_owned()
}

fn test_id(name: &str) -> TestId {
    TestId {
        binary: TestBinaryId {
            package: PackageName("app".into()),
            nextest_id: "app".into(),
        },
        name: name.into(),
    }
}

/// Every test ran at `revision`.
fn baseline(directory: &Path, context: Context, revision: Option<Revision>) -> Baseline {
    let snapshot = WorkspaceSnapshot::capture(directory, None, None, &[]).unwrap();
    let programs = [
        ArtifactId::Test(test_id("").binary),
        ArtifactId::Executable {
            package: PackageName("app".into()),
            target: "helper".into(),
        },
    ];
    let hits = Hits {
        programs: programs.into(),
        ..Hits::default()
    };
    let lost = TestCoverage::Incomplete {
        known: Hits::default(),
        gaps: Gaps::new([Gap::LostHits, Gap::OutsideRoot]).unwrap(),
    };
    let evidence = |coverage| TestEvidence {
        coverage,
        origin: revision.clone(),
    };
    Baseline {
        path_base: snapshot.workspace,
        context,
        refresh: Refresh {
            at: 1_700_000_000,
            revision: revision.clone(),
        },
        inputs: snapshot.inputs,
        scripts: BuildScripts::default(),
        compiled: BTreeMap::new(),
        links: BTreeMap::new(),
        tests: BTreeMap::from([
            (test_id("passes"), evidence(TestCoverage::Complete(hits))),
            (test_id("loses"), evidence(lost)),
        ]),
    }
}

// @mara verifies REQ-STATUS
// @mara verifies REQ-READ-ONLY
// @mara verifies ADR-STATUS-STATES
#[test]
fn a_missing_and_a_usable_baseline_are_successful_answers() {
    let project = Project::new();
    let root = project.root();
    let file = root.join(DEFAULT_PATH);
    let missing = json!({
        "report": "status",
        "version": 1,
        "outcome": "success",
        "baseline": file,
        "state": "missing",
    });
    assert_eq!(project.status(&root, &[]), missing);
    assert!(!root.join("target").exists());

    let head = Revision::new(&git(&root, &["rev-parse", "HEAD"])).unwrap();
    let identity = project.publish(&root, Some(head.clone()));
    let mut report = project.status(&root, &[]);
    let fields = report.as_object_mut().unwrap();
    let context = fields.remove("context").unwrap();
    let age = fields["refresh"]
        .as_object_mut()
        .unwrap()
        .remove("age_seconds");
    assert!(age.unwrap().as_u64().unwrap() > 60_000_000);
    let commit = json!({ "revision": head.as_str(), "relation": "same", "distance": 0 });
    assert_eq!(
        report,
        json!({
            "report": "status",
            "version": 1,
            "outcome": "success",
            "baseline": file,
            "state": "usable",
            "identity": identity,
            "format": 4,
            "path_base": "",
            "current_revision": head.as_str(),
            "refresh": { "at": 1_700_000_000, "commit": commit },
            "origins": [commit],
            "gaps": [{
                "package": "app",
                "binary": "app",
                "test": "loses",
                "gaps": ["lost-hits", "outside-root"],
            }],
            "programs": [
                { "kind": "test", "package": "app", "name": "app" },
                { "kind": "executable", "package": "app", "name": "helper" },
            ],
        })
    );
    let names: Vec<_> = context.as_array().unwrap().iter().collect();
    let names: Vec<_> = names.iter().map(|input| text(&input["input"])).collect();
    let expected = [
        "collector-build",
        "instrumentation",
        "toolchain",
        "nextest",
        "target",
        "manifests",
        "lockfile",
        "packages",
        "features",
        "compiler-flags",
        "cargo-profile",
        "nextest-profile",
        "options",
        "cargo-configuration",
        "env:DECLARED",
        "runtime:data/table.bin",
        "runtime:solver",
    ];
    assert_eq!(names, expected);
    assert!(!context.to_string().contains("a secret"));

    // Another place, relative to the working directory.
    fs::create_dir(root.join("cache")).unwrap();
    fs::copy(&file, root.join("cache/b.sqlite")).unwrap();
    let other = project.status(&root, &["--baseline", "cache/b.sqlite"]);
    assert_eq!(
        (&other["state"], &other["identity"]),
        (&json!("usable"), &json!(identity))
    );
    assert_eq!(
        project.status(&root, &["--baseline", "none"])["state"],
        "missing"
    );
}

// @mara verifies REQ-BASELINE-IDENTITY
// @mara verifies REQ-PATH-BASE
#[test]
fn a_copied_baseline_keeps_its_identity_in_another_checkout() {
    let project = Project::new();
    let root = project.root();
    let old = Revision::new(&git(&root, &["rev-parse", "HEAD"])).unwrap();
    let identity = project.publish(&root, Some(old.clone()));
    commit(&root, "next");

    let shallow = project.dir.path().join("shallow");
    let source = format!("file://{}", root.display());
    let arguments = [
        "clone",
        "-q",
        "--depth=1",
        &source,
        shallow.to_str().unwrap(),
    ];
    git(project.dir.path(), &arguments);
    let bare = project.dir.path().join("bare");
    for file in [
        "Cargo.toml",
        "Cargo.lock",
        "src/lib.rs",
        "data/table.bin",
        ".config/nextest.toml",
    ] {
        write(&bare, file, &fs::read_to_string(root.join(file)).unwrap());
    }
    let full = project.status(&root, &[]);
    assert_eq!(full["refresh"]["commit"]["relation"], "ancestor");
    assert_eq!(full["refresh"]["commit"]["distance"], 1);
    for copy in [&shallow, &bare] {
        fs::create_dir_all(copy.join("target/ripple")).unwrap();
        fs::copy(root.join(DEFAULT_PATH), copy.join(DEFAULT_PATH)).unwrap();
        let report = project.status(copy, &[]);
        assert_eq!(report["state"], "usable", "{report}");
        assert_eq!(report["identity"], json!(identity));
        // The history of either one lacks the commit.
        let commit = json!({ "revision": old.as_str(), "relation": "unknown", "distance": null });
        assert_eq!(report["refresh"]["commit"], commit);
        assert_eq!(report["current_revision"].is_null(), copy == &bare);
    }

    // In a repository around the workspace, every stored path would start from another directory.
    git(project.dir.path(), &["init", "-q"]);
    let base = PathBase::of(&bare).unwrap();
    let snapshot = WorkspaceSnapshot::capture(&bare, None, None, &[]).unwrap();
    assert_eq!(
        (&base.root, &base.workspace),
        (&snapshot.root, &snapshot.workspace)
    );
    assert_eq!(base.workspace, Path::new("bare"));
    let report = project.status(&bare, &[]);
    assert_eq!(report["state"], "incompatible");
    let reason = &report["reasons"][0];
    assert_eq!(
        (&reason["baseline"], &reason["current"]),
        (&json!(""), &json!("bare"))
    );
    assert_eq!(reason["input"], "path-base");
}

// @mara verifies REQ-CONTEXT
// @mara verifies ADR-CONTEXT-INPUTS
#[test]
fn how_many_tests_run_at_once_is_no_input() {
    let mut project = Project::new();
    let root = project.root();
    project.publish(&root, None);
    project.set("NEXTEST_TEST_THREADS", Some("7"));
    project.set("NEXTEST_RETRIES", Some("3"));
    // Nextest takes each of these only once.
    let requests: [&[&str]; 9] = [
        &["--test-threads", "4", "--retries=2"],
        &["-j1"],
        &["--jobs=3"],
        &["--jobs", "3"],
        &["-j", "-1"],
        &["-j-1"],
        &["--test-threads", "-1"],
        &["--ff"],
        &["--nff"],
    ];
    for args in requests {
        let args = [&["--"], args].concat();
        assert_eq!(project.reasons(&args), [""; 0], "{args:?}");
    }
    let configuration = root.join(".config/nextest.toml");
    write(
        &root,
        &configuration,
        "[profile.default]\ntest-threads = 9\n",
    );
    assert_eq!(project.reasons(&[]), [""; 0]);

    // A path rule and the layout of a manifest do not reach the build either.
    let rule = "[[package.metadata.ripple.rule]]\npaths = ['a']\nfilterset = 'all()'\n";
    write(&root, "Cargo.toml", &format!("# Comment\n{MANIFEST}{rule}"));
    assert_eq!(project.reasons(&[]), [""; 0]);

    // The rest of the profile counts.
    write(
        &root,
        &configuration,
        "[profile.default]\ndefault-filter = 'none()'\n",
    );
    assert_eq!(project.reasons(&[]), ["nextest-profile"]);
}

// @mara verifies REQ-CONTEXT
// @mara verifies ADR-CONTEXT-INPUTS
#[test]
fn an_option_that_changes_the_build_is_named() {
    let project = Project::new();
    let root = project.root();
    project.publish(&root, None);

    let requests: [(&[&str], &[&str]); 6] = [
        (&["--target", "aarch64-unknown-linux-gnu"], &["target"]),
        (&["-F", "slow"], &["features"]),
        (&["--no-default-features"], &["features"]),
        (&["-r"], &["cargo-profile"]),
        (&["-P", "ci"], &["nextest-profile"]),
        (
            &["--config", "build.rustflags=['-Cdebuginfo=0']"],
            &["compiler-flags", "options"],
        ),
    ];
    for (args, inputs) in requests {
        let args = [&["--"], args].concat();
        assert_eq!(project.reasons(&args), inputs, "{args:?}");
    }
}

// @mara verifies REQ-CONTEXT
// @mara verifies ADR-CONTEXT-INPUTS
// @mara verifies ADR-DECLARED-INPUTS
#[test]
fn a_changed_variable_is_named_and_an_unset_one_is_not_empty() {
    let mut project = Project::new();
    let root = project.root();
    project.publish(&root, None);
    let compiler = project.dir.path().join("other-rustc");
    program(
        compiler.clone(),
        "#!/bin/sh\nrustc \"$@\" | sed '1s/.*/rustc 9.9.9/'\n",
    );
    let variables = [
        ("DECLARED", Some("another"), "env:DECLARED"),
        ("DECLARED", Some(""), "env:DECLARED"),
        ("DECLARED", Some("unset"), "env:DECLARED"),
        ("DECLARED", None, "env:DECLARED"),
        ("RUSTC", compiler.to_str(), "toolchain"),
        ("RUSTFLAGS", Some("--cfg other"), "compiler-flags"),
        ("CARGO_PROFILE_TEST_OPT_LEVEL", Some("1"), "cargo-profile"),
        (
            "CARGO_BUILD_TARGET",
            Some("aarch64-unknown-linux-gnu"),
            "target",
        ),
    ];
    let mut seen = Vec::new();
    for (name, value, input) in variables {
        let previous = project.set(name, value);
        let report = project.status(&root, &[]);
        assert_eq!(named(&report), [input], "{name}={value:?}");
        assert!(!report.to_string().contains("a secret"));
        seen.push(text(&report["reasons"][0]["current"]));
        project.set(
            name,
            previous.as_deref().map(|value| value.to_str().unwrap()),
        );
    }
    assert_eq!(seen[3], "unset");
    assert!(seen[4].contains("rustc 9.9.9"), "{}", seen[4]);
    assert!(seen[..3].iter().all(|value| value.starts_with("sha256:")));
    assert_ne!(seen[0], seen[1]);
    assert_ne!(seen[1], seen[2]);
}

// @mara verifies REQ-CONTEXT
// @mara verifies ADR-CONTEXT-INPUTS
// @mara verifies ADR-DECLARED-INPUTS
#[test]
fn a_changed_file_or_declaration_is_named() {
    let project = Project::new();
    let root = project.root();
    project.publish(&root, None);
    let solver = project.dir.path().join("bin/solver");
    let files = [
        (
            root.join("Cargo.toml"),
            format!("{MANIFEST}[profile.dev]\ndebug = 0\n"),
            "manifests",
        ),
        (root.join("Cargo.lock"), "version = 3\n".into(), "lockfile"),
        (
            root.join("data/table.bin"),
            "2".into(),
            "runtime:data/table.bin",
        ),
        (solver, "#!/bin/sh\nexit 1\n".into(), "runtime:solver"),
    ];
    for (path, changed, input) in files {
        let previous = fs::read_to_string(&path).unwrap();
        fs::write(&path, changed).unwrap();
        assert_eq!(project.reasons(&[]), [input]);
        fs::write(&path, previous).unwrap();
    }
    assert_eq!(project.reasons(&[]), [""; 0]);
    fs::remove_file(root.join("data/table.bin")).unwrap();
    let report = project.status(&root, &[]);
    assert_eq!(report["reasons"][0]["current"], "missing");
    write(&root, "data/table.bin", "1");

    // A new declaration has no value in the baseline.
    let declared = MANIFEST.replace("[\"DECLARED\"]", "[\"DECLARED\", \"NEW\"]");
    write(&root, "Cargo.toml", &declared);
    let report = project.status(&root, &[]);
    assert_eq!(report["reasons"].as_array().unwrap().len(), 1);
    assert_eq!(report["reasons"][0]["input"], "env:NEW");
    assert_eq!(report["reasons"][0]["baseline"], Json::Null);
    assert_eq!(report["reasons"][0]["current"], "unset");
}

// @mara verifies REQ-STATUS
// @mara verifies ADR-REFRESH-POINT
// @mara verifies REQ-BASELINE-IDENTITY
#[test]
fn the_comparison_point_is_the_refresh_and_not_the_origin_of_a_test() {
    let project = Project::new();
    let root = project.root();
    let main = git(&root, &["branch", "--show-current"]);
    let a = commit(&root, "a");
    git(&root, &["checkout", "-q", "-b", "side"]);
    let side = commit(&root, "side");
    git(&root, &["checkout", "-q", &main]);
    commit(&root, "between");
    let b = commit(&root, "b");

    // One test kept its coverage from A, one from a branch. The refresh at B ran the third.
    let mut refreshed = baseline(&root, project.context(&root, &[]), Some(b.clone()));
    let origins = [("loses", &a), ("passes", &side), ("new", &b)];
    let evidence = refreshed.tests[&test_id("passes")].clone();
    for (name, origin) in origins {
        let test = refreshed.tests.entry(test_id(name));
        test.or_insert(evidence.clone()).origin = Some(origin.clone());
    }
    let file = root.join(DEFAULT_PATH);
    let first = publish(&file, &refreshed, None).unwrap();
    commit(&root, "current");

    let report = project.status(&root, &[]);
    assert_eq!(report["identity"], first.to_string());
    let commit = |revision: &Revision, relation, distance: Option<u64>| json!({ "revision": revision.as_str(), "relation": relation, "distance": distance });
    let at_b = commit(&b, "ancestor", Some(1));
    assert_eq!(report["refresh"]["commit"], at_b);
    let mut expected = [
        commit(&a, "ancestor", Some(3)),
        commit(&side, "diverged", None),
        at_b.clone(),
    ];
    expected.sort_by_key(|commit| text(&commit["revision"]));
    assert_eq!(report["origins"], json!(expected));

    // The same refresh with other origins stays the comparison point, but is another snapshot.
    for evidence in refreshed.tests.values_mut() {
        evidence.origin = Some(a.clone());
    }
    let second = publish(&file, &refreshed, Some(first)).unwrap();
    assert_ne!(first, second);
    let report = project.status(&root, &[]);
    assert_eq!(report["identity"], second.to_string());
    assert_eq!(report["refresh"]["commit"], at_b);
    assert_eq!(report["origins"], json!([commit(&a, "ancestor", Some(3))]));

    // Going back leaves the baseline ahead of the checkout.
    git(&root, &["checkout", "-q", a.as_str()]);
    let report = project.status(&root, &[]);
    assert_eq!(
        report["refresh"]["commit"],
        commit(&b, "descendant", Some(2))
    );
}

// @mara verifies REQ-STATUS
// @mara verifies REQ-READ-ONLY
// @mara verifies ADR-STATUS-STATES
#[test]
fn an_unreadable_baseline_is_an_error_with_its_own_code() {
    let project = Project::new();
    let root = project.root();
    project.publish(&root, None);
    let file = root.join(DEFAULT_PATH);
    let intact = fs::read(&file).unwrap();
    let version = {
        let other = root.join("other.sqlite");
        fs::copy(&file, &other).unwrap();
        let connection = Connection::open(&other).unwrap();
        connection.execute_batch("PRAGMA user_version = 7").unwrap();
        connection.close().unwrap();
        fs::read(other).unwrap()
    };
    let cases = [
        ("damaged", intact[..intact.len() / 2].to_vec(), Json::Null),
        ("not-a-baseline", b"notes".repeat(300), Json::Null),
        ("other-format", version, json!(7)),
    ];
    let check = |problem: &str, format: Json| {
        let report = project.status(&root, &[]);
        assert_eq!(report["outcome"], "error", "{report}");
        assert_eq!(report["state"], "unreadable");
        assert_eq!(report["problem"], problem, "{report}");
        assert_eq!(report["format"], format);
        assert_eq!(report["failure"]["previous_baseline"], "unverified");
        assert!(!report["failure"]["recovery"].as_str().unwrap().is_empty());
    };
    for (problem, bytes, format) in cases {
        fs::write(&file, bytes).unwrap();
        check(problem, format);
    }
    fs::write(&file, &intact).unwrap();
    for suffix in ["-wal", "-journal"] {
        let beside = root.join(format!("{DEFAULT_PATH}{suffix}"));
        fs::write(&beside, "pending").unwrap();
        check("unsettled", Json::Null);
        fs::remove_file(beside).unwrap();
    }
    assert_eq!(project.status(&root, &[])["state"], "usable");
}

// @mara verifies ADR-STATUS-STATES
// @mara verifies ADR-DECLARED-INPUTS
// @mara verifies ADR-CARGO-METADATA
#[test]
fn an_unknown_current_context_is_an_error_without_a_state() {
    let mut project = Project::new();
    let root = project.root();
    project.publish(&root, None);
    let previous = project.set("RUSTC", Some("/nonexistent/rustc"));
    let report = project.status(&root, &[]);
    assert_eq!(report["outcome"], "error");
    assert_eq!(report["state"], Json::Null);
    assert_eq!(report["failure"]["previous_baseline"], "intact");
    let reason = text(&report["failure"]["reason"]);
    assert!(reason.contains("/nonexistent/rustc"), "{reason}");
    project.set(
        "RUSTC",
        previous.as_deref().and_then(|value| value.to_str()),
    );

    for (declaration, named) in [
        ("environment = 'TMPDIR'", "ripple.environment` is"),
        ("environment = ['A', '']", "ripple.environment[1]`"),
        ("environment = ['A=B']", "ripple.environment[0]`"),
        ("runtime = [1]", "ripple.runtime[0]`"),
    ] {
        let start = MANIFEST.find("environment").unwrap();
        write(
            &root,
            "Cargo.toml",
            &format!("{}{declaration}\n", &MANIFEST[..start]),
        );
        let report = project.status(&root, &[]);
        assert_eq!(report["failure"]["previous_baseline"], "unverified");
        let reason = text(&report["failure"]["reason"]);
        assert!(reason.contains(named), "{reason}");
    }
}

/// A workspace whose member `b` alone enables a feature of the package that both use.
fn members(project: &Project) {
    let root = project.root();
    write(
        &root,
        "Cargo.toml",
        "[workspace]\nresolver = '3'\nmembers = ['a', 'b', 'shared']\n",
    );
    let uses = [("a", ""), ("b", ", features = ['loud']"), ("shared", "")];
    for (name, features) in uses {
        let mut manifest = format!("[package]\nname = '{name}'\nversion = '0.1.0'\n");
        manifest += &match name {
            "shared" => "[features]\nloud = []\n".to_owned(),
            _ => format!("[dependencies]\nshared = {{ path = '../shared'{features} }}\n"),
        };
        write(&root, format!("{name}/Cargo.toml"), &manifest);
        write(&root, format!("{name}/src/lib.rs"), "");
    }
}

// @mara verifies REQ-CONTEXT
// @mara verifies ADR-CONTEXT-INPUTS
#[test]
fn the_packages_built_together_are_an_input() {
    let mut project = Project::new();
    members(&project);
    let reasons = project.reasons_after(&["-p", "a"], |_| ["--workspace"]);
    assert_eq!(reasons, ["packages"]);
    let reasons = project.reasons_after(&["-p", "a", "--package=b"], |_| ["-pb", "-p=a"]);
    assert_eq!(reasons, [""; 0]);
    // Without options, Cargo builds the package of the working directory.
    fs::remove_file(project.root().join(DEFAULT_PATH)).unwrap();
    project.publish(&project.root(), None);
    assert_eq!(
        named(&project.status(&project.root().join("a"), &[])),
        ["packages"]
    );
}

/// With the old resolver, the package of the current manifest decides features of other packages.
// @mara verifies REQ-CONTEXT
// @mara verifies ADR-CONTEXT-INPUTS
#[test]
fn the_package_of_the_current_manifest_is_an_input() {
    let project = Project::new();
    members(&project);
    let context = |directory: &str, args: &[&str]| {
        let directory = project.root().join(directory);
        project.context(&directory, &[&["--package", "shared"], args].concat())
    };
    for features in [&[][..], &["--features", "loud"]] {
        let shared = context("shared", features);
        for other in ["", "a"] {
            let differences = context(other, features).differences(&shared);
            let names = differences.iter().map(|found| &found.input);
            assert!(names.eq([&InputName::Packages]), "{differences:?}");
        }
        // Cargo finds the manifest above, and an option names the same one.
        assert_eq!(context("shared/src", features), shared);
        let manifest = [features, &["--manifest-path", "../shared/Cargo.toml"]].concat();
        assert_eq!(context("a", &manifest), shared);
    }
}

/// Without `--package`, a request fits its own baseline, at the root and in a package.
// @mara verifies REQ-CONTEXT
#[test]
fn a_request_without_packages_fits_its_own_baseline() {
    let project = Project::new();
    members(&project);
    let root = project.root();
    let file = root.join(DEFAULT_PATH);
    for directory in [root.clone(), root.join("a")] {
        let _ = fs::remove_file(&file);
        let baseline = baseline(&root, project.context(&directory, &[]), None);
        publish(&file, &baseline, None).unwrap();
        let report = project.status(&directory, &[]);
        assert_eq!(report["state"], "usable", "{report}");
    }
}

// @mara verifies REQ-CONTEXT
// @mara verifies ADR-CONTEXT-INPUTS
#[test]
fn the_default_cargo_profile_is_test() {
    let mut project = Project::new();
    let reasons = project.reasons_after(&[], |_| ["--cargo-profile", "dev"]);
    assert_eq!(reasons, ["cargo-profile"]);
    let reasons = project.reasons_after(&[], |_| ["--cargo-profile", "test"]);
    assert_eq!(reasons, [""; 0]);
}

// @mara verifies REQ-CONTEXT
#[test]
fn short_options_count_in_any_combination() {
    let mut project = Project::new();
    let reasons = project.reasons_after(&["-Fslow"], |_| ["-rFslow"]);
    assert_eq!(reasons, ["cargo-profile"]);
    let root = project.root();
    let long = project.context(&root, &["--release", "--features", "slow"]);
    for args in [
        &["-rFslow"][..],
        &["-vrF=slow"],
        &["-r", "-F", "slow"],
        &["-vrF", "slow"],
    ] {
        assert_eq!(project.context(&root, args), long, "{args:?}");
    }
}

// @mara verifies REQ-CONTEXT
// @mara verifies ADR-DECLARED-INPUTS
#[test]
fn cargo_can_set_a_declared_variable() {
    let mut project = Project::new();
    let configure = |entry: &'static str| {
        move |project: &mut Project| {
            let text = format!("[env]\nDECLARED = {entry}\nOTHER = 'secret'\n");
            write(&project.root(), ".cargo/config.toml", &text);
            []
        }
    };
    let forced = "{ value = 'blue', force = true }";
    assert_eq!(
        project.reasons_after(&[], configure(forced)),
        ["cargo-configuration", "env:DECLARED"]
    );
    let relative = "{ value = 'blue', force = true, relative = true }";
    assert_eq!(
        project.reasons_after(&[], configure(relative)),
        ["cargo-configuration", "env:DECLARED"]
    );
    let report = project.status(&project.root(), &[]);
    assert!(!report.to_string().contains("blue"), "{report}");

    // The entry can also replace the search path of a declared program.
    let path = |project: &mut Project| {
        let text = "[env]\nPATH = { value = '/nonexistent', force = true }\n";
        write(&project.root(), ".cargo/config.toml", text);
        []
    };
    fs::remove_file(project.root().join(".cargo/config.toml")).unwrap();
    assert_eq!(
        project.reasons_after(&[], path),
        ["cargo-configuration", "runtime:solver"]
    );
}

// @mara verifies REQ-CONTEXT
#[test]
fn compiler_flags_keep_the_bounds_of_each_argument() {
    let mut project = Project::new();
    project.set(
        "CARGO_ENCODED_RUSTFLAGS",
        Some("-Cmetadata=abc\u{1f}--cfg\u{1f}alt"),
    );
    let reasons = project.reasons_after(&[], |project| {
        project.set("CARGO_ENCODED_RUSTFLAGS", Some("-Cmetadata=abc --cfg alt"));
        []
    });
    assert_eq!(reasons, ["compiler-flags"]);
}

// @mara verifies REQ-CONTEXT
// @mara verifies ADR-CONTEXT-INPUTS
#[test]
fn manifests_of_local_packages_outside_the_workspace_count() {
    let mut project = Project::new();
    let base = project.dir.path().to_owned();
    let package = |name: &str, rest: &str| {
        let text = format!("[package]\nname = '{name}'\nversion = '0.1.0'\n{rest}");
        write(&base, format!("{name}/Cargo.toml"), &text);
        write(&base, format!("{name}/src/lib.rs"), "");
    };
    package("near", "[dependencies]\nfar = { path = '../far' }\n");
    package("far", "[features]\nloud = []\n");
    package("patched", "[features]\nloud = []\n");
    let uses = "[dependencies]\nnear = { path = '../near' }\n\
                [patch.crates-io]\npatched = { path = '../patched' }\n";
    write(&project.root(), "Cargo.toml", &format!("{MANIFEST}{uses}"));

    let loud = "[features]\ndefault = ['loud']\nloud = []\n";
    for name in ["far", "patched"] {
        let reasons = project.reasons_after(&[], |_| {
            package(name, loud);
            []
        });
        assert_eq!(reasons, ["manifests"], "{name}");
    }
}

// @mara verifies REQ-CONTEXT
#[test]
fn every_source_of_the_target_counts() {
    let mut project = Project::new();
    let host = format!("{}-unknown-linux-gnu", std::env::consts::ARCH);
    project.set("CARGO_BUILD_TARGET", Some(&host));
    let reasons = project.reasons_after(&[], |_| {
        ["--config", "build.target=\"aarch64-unknown-linux-musl\""]
    });
    assert_eq!(reasons, ["target", "options"]);

    // A relative specification in a file starts from the directory above `.cargo`.
    let root = project.root();
    write(
        &root,
        ".cargo/config.toml",
        "[build]\ntarget = ['spec/own.json']\n",
    );
    write(&root, "spec/own.json", "{}");
    let reasons = project.reasons_after(&[], |project| {
        write(&project.root(), "spec/own.json", "{ }");
        []
    });
    assert_eq!(reasons, ["target"]);
}

// @mara verifies REQ-CONTEXT
// @mara verifies ADR-DECLARED-INPUTS
#[test]
fn a_program_that_this_user_cannot_start_is_skipped() {
    let mut project = Project::new();
    let reasons = project.reasons_after(&[], |project| {
        let blocked = project.dir.path().join("blocked");
        program(blocked.join("solver"), "another");
        // Others could start it, but the owner cannot.
        let mode = Permissions::from_mode(0o605);
        fs::set_permissions(blocked.join("solver"), mode).unwrap();
        let path = project.variables[OsStr::new("PATH")].clone().unwrap();
        let path = [blocked].into_iter().chain(std::env::split_paths(&path));
        let path = std::env::join_paths(path).unwrap();
        project.variables.insert("PATH".into(), Some(path));
        []
    });
    assert_eq!(reasons, [""; 0]);
}

// @mara verifies REQ-CONTEXT
#[test]
fn a_configured_compiler_is_found_from_a_member_directory() {
    let project = Project::new();
    members(&project);
    let root = project.root();
    let compiler = |version: &str| {
        let script = format!("#!/bin/sh\nrustc \"$@\" | sed '1s/.*/rustc {version}/'\n");
        program(root.join("tools/rustc"), &script);
    };
    write(
        &root,
        ".cargo/config.toml",
        "[build]\nrustc = 'tools/rustc'\n[target.'cfg(windows)']\nrunner = 'run --token hush'\n",
    );
    compiler("9.9.9");
    let member = root.join("a");
    let snapshot = baseline(&root, project.context(&member, &[]), None);
    publish(&root.join(DEFAULT_PATH), &snapshot, None).unwrap();
    let report = project.status(&member, &[]);
    assert_eq!(report["state"], "usable", "{report}");
    assert!(report.to_string().contains("rustc 9.9.9"), "{report}");
    assert!(!report.to_string().contains("hush"), "{report}");
    compiler("9.9.10");
    assert_eq!(named(&project.status(&member, &[])), ["toolchain"]);
}

// @mara verifies REQ-CONTEXT
// @mara verifies ADR-CONTEXT-INPUTS
#[test]
fn a_file_that_only_schedules_tests_equals_none() {
    let mut project = Project::new();
    let configure = |text: &'static str| {
        move |project: &mut Project| {
            write(&project.root(), ".config/nextest.toml", text);
            []
        }
    };
    let file = project.root().join(".config/nextest.toml");
    fs::remove_file(&file).unwrap();
    let scheduling = "[profile.default]\ntest-threads = 3\n\
                      [[profile.default.overrides]]\nfilter = 'all()'\nretries = 2\n";
    assert_eq!(project.reasons_after(&[], configure(scheduling)), [""; 0]);
    let group = "[test-groups.one]\nmax-threads = 2\n\
                 [[profile.default.overrides]]\nfilter = 'all()'\ntest-group = 'one'\n";
    write(&project.root(), &file, group);
    let more = "[test-groups.one]\nmax-threads = 3\n\
                [[profile.default.overrides]]\nfilter = 'all()'\ntest-group = 'one'\n";
    assert_eq!(project.reasons_after(&[], configure(more)), [""; 0]);
}

// @mara verifies REQ-CONTEXT
#[test]
fn a_tool_configuration_counts() {
    let project = Project::new();
    let file = project.root().join("tool.toml");
    let option = format!("own:{}", file.display());
    let args = ["--tool-config-file", &option];
    let configure = |timeout: &str| {
        let text = format!("[profile.default]\nslow-timeout = '{timeout}'\n");
        fs::write(&file, text).unwrap();
    };
    configure("1s");
    let context = project.context(&project.root(), &args);
    configure("2s");
    let changed = project.context(&project.root(), &args);
    let differences = changed.differences(&context);
    let names: Vec<_> = differences.iter().map(|found| &found.input).collect();
    assert_eq!(names, [&InputName::NextestProfile]);
}

// @mara verifies REQ-CONTEXT
// @mara verifies ADR-CONTEXT-INPUTS
#[test]
fn the_junit_report_is_no_input_but_everything_beside_it_is() {
    const SCRIPT: &str = "experimental = ['setup-scripts']\n\
                          [scripts.setup.seed]\ncommand = 'seed'\n";
    let project = Project::new();
    let root = project.root();
    let own = root.join(".config/nextest.toml");
    let tool = project.dir.path().join("tool.toml");
    let option = format!("--tool-config-file=runner:{}", tool.display());
    write(&root, &own, SCRIPT);
    fs::write(&tool, "").unwrap();
    project.publish(&root, None);

    // Each text follows the script, in the file of the repository or of a tool.
    let differ = |text: &str| {
        write(&root, &own, &format!("{SCRIPT}{text}"));
        let in_repository = project.reasons(&[]);
        write(&root, &own, SCRIPT);
        fs::write(&tool, text).unwrap();
        assert_eq!(project.reasons(&["--", &option]), in_repository, "{text}");
        in_repository
    };
    let junit = "[profile.default.junit]\npath = '/some/where/junit.xml'\n";
    let every_key = "[profile.default.junit]\npath = 'junit.xml'\nreport-name = 'mine'\n\
                     store-success-output = true\nstore-failure-output = false\n\
                     report-skipped = 'all'\n";
    let override_only = "[[profile.default.overrides]]\nfilter = 'all()'\n\
                         junit.store-success-output = true\njunit.store-failure-output = false\n\
                         junit.report-skipped = 'ignored'\n";
    for text in [junit, every_key, override_only] {
        assert_eq!(differ(text), [""; 0], "{text}");
    }
    for more in [
        "future-key = true\n",
        // Nextest does not know these keys in an override.
        "[[profile.default.overrides]]\nfilter = 'all()'\njunit.path = 'junit.xml'\n",
        "[[profile.default.overrides]]\nfilter = 'all()'\njunit.report-name = 'mine'\n",
        // Ripple reads from the report whether a flaky test failed.
        "flaky-fail-status = 'success'\n",
        "[[profile.default.overrides]]\nfilter = 'all()'\njunit.flaky-fail-status = 'success'\n",
        "[profile.default]\ndefault-filter = 'none()'\n",
        "[[profile.default.overrides]]\nfilter = 'all()'\nrun-extra-args = ['--nocapture']\n",
        "[[profile.default.overrides]]\nplatform = 'cfg(unix)'\ndefault-filter = 'none()'\n",
        "[[profile.default.scripts]]\nfilter = 'all()'\nsetup = 'seed'\n",
        "[scripts.setup.other]\ncommand = 'other'\n",
        "[store]\ndir = 'elsewhere'\n",
    ] {
        assert_eq!(
            differ(&format!("{junit}{more}")),
            ["nextest-profile"],
            "{more}"
        );
    }
}

// @mara verifies REQ-CONTEXT
// @mara verifies ADR-CONTEXT-INPUTS
#[test]
fn only_the_output_settings_of_a_setup_script_are_no_input() {
    // Nextest still accepts the old name of the table.
    for table in ["script", "scripts.setup"] {
        let script =
            format!("experimental = ['setup-scripts']\n[{table}.seed]\ncommand = 'seed'\n");
        let project = Project::new();
        let root = project.root();
        let own = root.join(".config/nextest.toml");
        write(&root, &own, &script);
        project.publish(&root, None);

        let output = "junit.store-success-output = false\njunit.store-failure-output = false\n";
        write(&root, &own, &format!("{script}{output}"));
        assert_eq!(project.reasons(&[]), [""; 0], "{table}");
        for unknown in [
            "path = 'junit.xml'",
            "report-name = 'mine'",
            "report-skipped = 'all'",
            "flaky-fail-status = 'success'",
        ] {
            write(&root, &own, &format!("{script}junit.{unknown}\n"));
            assert_eq!(
                project.reasons(&[]),
                ["nextest-profile"],
                "{table} {unknown}"
            );
        }
        write(&root, &own, &script.replace("'seed'", "'other'"));
        assert_eq!(project.reasons(&[]), ["nextest-profile"], "{table}");
    }
}

// @mara verifies REQ-CONTEXT
// @mara verifies ADR-CONTEXT-INPUTS
#[test]
fn only_the_order_of_the_setup_scripts_counts() {
    let project = Project::new();
    let root = project.root();
    let own = root.join(".config/nextest.toml");
    let tool = |name: &str| project.dir.path().join(format!("{name}.toml"));
    let options = ["one", "two"].map(|name| {
        let path = tool(name);
        format!("--tool-config-file={name}:{}", path.display())
    });
    let [one, two] = options.each_ref().map(String::as_str);
    let differ = |before: &Context, args: &[&str]| {
        let differences = project.context(&root, args).differences(before);
        let names = differences.iter().map(|found| found.input.clone());
        names.collect::<Vec<_>>()
    };

    // Nextest still accepts the old name of the table.
    for table in ["scripts.setup", "script"] {
        let script = |name: &str| format!("[{table}.'{name}']\ncommand = '{name}'\n");
        let (a, b) = (script("a"), script("b"));
        write(&root, &own, &format!("{a}{b}"));
        let before = project.context(&root, &[]);
        write(&root, &own, &format!("{b}{a}"));
        assert_eq!(differ(&before, &[]), [InputName::NextestProfile], "{table}");
        // Nextest puts a script at the place of its own table, not of one below it.
        let below = format!("[{table}.a.junit]\nstore-success-output = true\n");
        write(&root, &own, &format!("{below}{b}{a}"));
        assert_eq!(differ(&before, &[]), [InputName::NextestProfile], "{table}");
        write(&root, &own, &format!("# Comment\n{a}\n{b}"));
        assert_eq!(differ(&before, &[]), [], "{table}");

        let (a, b) = (script("@tool:one:a"), script("@tool:one:b"));
        fs::write(tool("one"), format!("{a}{b}")).unwrap();
        fs::write(tool("two"), script("@tool:two:a")).unwrap();
        let before = project.context(&root, &[one, two]);
        assert_eq!(differ(&before, &[one, two]), [], "{table}");
        // Nextest starts the scripts of the last tool first.
        assert_eq!(
            differ(&before, &[two, one]),
            [InputName::NextestProfile],
            "{table}"
        );
        fs::write(tool("one"), format!("{b}{a}")).unwrap();
        assert_eq!(
            differ(&before, &[one, two]),
            [InputName::NextestProfile],
            "{table}"
        );
    }

    // The same tables and keys in another order.
    let scripts = "[scripts.setup.b]\ncommand = 'b'\n[scripts.setup.a]\ncommand = 'a'\n";
    let text = format!(
        "[test-groups.one]\nmax-threads = 1\n[test-groups.two]\nmax-threads = 2\n\
         [scripts.wrapper.x]\ncommand = 'x'\n[scripts.wrapper.y]\ncommand = 'y'\n{scripts}\
         [profile.default]\nfail-fast = false\nslow-timeout = '9s'\n[profile.ci]\nfail-fast = true\n"
    );
    let other = "[profile.ci]\nfail-fast = true\n\
                 [profile.default]\nslow-timeout = '9s'\nfail-fast = false\n\
                 [scripts.setup.b]\ncommand = 'b'\n[scripts.wrapper.y]\ncommand = 'y'\n\
                 [scripts.setup.a]\ncommand = 'a'\n[scripts.wrapper.x]\ncommand = 'x'\n\
                 [test-groups.two]\nmax-threads = 2\n[test-groups.one]\nmax-threads = 1\n";
    write(&root, &own, &text);
    fs::write(tool("one"), &text).unwrap();
    let before = project.context(&root, &[one]);
    write(&root, &own, other);
    fs::write(tool("one"), other).unwrap();
    assert_eq!(differ(&before, &[one]), []);
}

// @mara verifies REQ-CONTEXT
#[test]
fn the_line_endings_of_the_lockfile_do_not_count() {
    let mut project = Project::new();
    let reasons = project.reasons_after(&[], |project| {
        write(&project.root(), "Cargo.lock", "version = 4\r\n");
        []
    });
    assert_eq!(reasons, [""; 0]);
    let reasons = project.reasons_after(&[], |project| {
        fs::remove_file(project.root().join("Cargo.lock")).unwrap();
        write(&project.root(), "Cargo.lock", "");
        []
    });
    assert_eq!(reasons, ["lockfile"]);
}

// @mara verifies REQ-CONTEXT
// @mara verifies REQ-PATH-BASE
#[test]
fn equal_checkouts_in_two_places_agree() {
    let context = || {
        let mut project = Project::new();
        let root = project.root();
        let near = "[package]\nname = 'near'\nversion = '0.1.0'\n";
        write(project.dir.path(), "near/Cargo.toml", near);
        write(project.dir.path(), "near/src/lib.rs", "");
        let uses = "[dependencies]\nnear = { path = '../near' }\n";
        write(&root, "Cargo.toml", &format!("{MANIFEST}{uses}"));
        let config = "[env]\nDECLARED = { value = 'here', relative = true }\n";
        write(&root, ".cargo/config.toml", config);
        let wrapper = root.join("tools/wrap");
        project.set("RUSTC_WRAPPER", wrapper.to_str());
        project.set("RUSTFLAGS", Some(&format!("-L{}/lib", root.display())));
        project.context(&root, &[])
    };
    let (one, other) = (context(), context());
    assert_eq!(one.differences(&other), []);
    let flags = one.0[&InputName::CompilerFlags].to_string();
    assert_eq!(flags, "{\"RUSTFLAGS\":\"-L<root>/lib\"}");
}

// @mara verifies REQ-CONTEXT
// @mara verifies ADR-CONTEXT-INPUTS
#[test]
fn a_wrapper_outside_the_checkout_counts_by_its_file_name() {
    let mut project = Project::new();
    let root = project.root();
    let outside = project.dir.path().join("outside");
    let mut context = |wrapper: &Path| {
        project.set("RUSTC_WRAPPER", wrapper.to_str());
        project.context(&root, &[])
    };
    let cache = context(&outside.join("bin/cache"));
    // A compiler cache has another place on each machine.
    assert_eq!(
        cache.differences(&context(&outside.join("other/cache"))),
        []
    );
    let toolchain = cache.0[&InputName::Toolchain].to_string();
    assert!(
        toolchain.contains("\"RUSTC_WRAPPER\":\"cache\""),
        "{toolchain}"
    );
    let named = |other: &Context| {
        let differences = cache.differences(other);
        differences
            .iter()
            .map(|mismatch| mismatch.input.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        named(&context(&outside.join("bin/another"))),
        [InputName::Toolchain]
    );
    // Inside the checkout, the place tells two wrappers of one name apart.
    let inside = context(&root.join("tools/cache"));
    assert_eq!(named(&inside), [InputName::Toolchain]);
    let differences = inside.differences(&context(&root.join("other/cache")));
    assert_eq!(differences.len(), 1, "{differences:?}");
    // A link to the checkout leads inside it too.
    let link = outside.join("link");
    fs::create_dir_all(root.join("one")).unwrap();
    fs::create_dir_all(root.join("two")).unwrap();
    fs::create_dir_all(&outside).unwrap();
    std::os::unix::fs::symlink(&root, &link).unwrap();
    let linked = context(&link.join("one/cache"));
    assert_eq!(named(&linked), [InputName::Toolchain]);
    assert_eq!(
        linked.differences(&context(&link.join("two/cache"))).len(),
        1
    );
    // A directory is no program.
    let directory = format!("{}/", outside.join("bin/cache").display());
    assert_eq!(
        named(&context(Path::new(&directory))),
        [InputName::Toolchain]
    );
}

// @mara verifies ADR-STATUS-STATES
#[test]
fn a_cargo_that_cannot_show_its_configuration_is_an_error() {
    let mut project = Project::new();
    project.publish(&project.root(), None);
    let cargo = project.dir.path().join("other-cargo");
    project.set("CARGO", cargo.to_str());
    for answer in ["echo 'no such command' >&2; exit 101", "echo '[]'; exit"] {
        let script =
            format!("#!/bin/sh\ncase \"$*\" in *config*) {answer} ;; esac\nexec cargo \"$@\"\n");
        program(cargo.clone(), &script);
        let report = project.status(&project.root(), &[]);
        assert_eq!(report["outcome"], "error");
        assert_eq!(report["state"], Json::Null);
        assert_eq!(report["failure"]["previous_baseline"], "intact");
        let reason = text(&report["failure"]["reason"]);
        assert!(reason.contains("cargo config get"), "{reason}");
    }
}

impl Project {
    /// Write a package without dependencies of its own beside the workspace.
    fn package(&self, path: &str, rest: &str) {
        let name = Path::new(path).file_name().unwrap().to_str().unwrap();
        let text = format!("[package]\nname = '{name}'\nversion = '0.1.0'\n{rest}");
        write(self.dir.path(), format!("{path}/Cargo.toml"), &text);
        write(self.dir.path(), format!("{path}/src/lib.rs"), "");
    }

    /// The reason for a report without a state.
    fn error(&self, args: &[&str]) -> String {
        let report = self.status(&self.root(), args);
        assert_eq!(report["outcome"], "error", "{report}");
        assert_eq!(report["state"], Json::Null);
        assert_eq!(report["failure"]["previous_baseline"], "intact");
        text(&report["failure"]["reason"])
    }
}

const LOUD: &str = "[features]\ndefault = ['loud']\nloud = []\n";

// @mara verifies REQ-CONTEXT
// @mara verifies ADR-CONTEXT-INPUTS
#[test]
fn a_named_feature_counts_beside_all_features() {
    let mut project = Project::new();
    let reasons = project.reasons_after(&["--all-features"], |_| ["--all-features", "-Fdep/loud"]);
    assert_eq!(reasons, ["features"]);
    let reasons = project.reasons_after(&["--all-features"], |_| {
        ["--all-features", "--no-default-features"]
    });
    assert_eq!(reasons, ["features"]);
}

// @mara verifies REQ-CONTEXT
// @mara verifies ADR-CONTEXT-INPUTS
#[test]
fn an_option_that_ripple_does_not_know_counts() {
    let mut project = Project::new();
    let requests: [(&[&str], &str); 6] = [
        (&["-Zpanic-abort-tests"], "-Z sha256:"),
        (&["-Z", "panic-abort-tests"], "-Z sha256:"),
        (&["--from-the-future", "hush"], "--from-the-future sha256:"),
        (&["--from-the-future=hush"], "--from-the-future sha256:"),
        (&["--tracer", "env COOKIE=hush"], "--tracer sha256:"),
        (&["--lib"], "--lib"),
    ];
    for (args, named_as) in requests {
        project.reasons_after(&[], |_| []);
        let report = project.status(&project.root(), &[&["--"], args].concat());
        assert_eq!(named(&report), ["options"], "{args:?}");
        let current = text(&report["reasons"][0]["current"]);
        assert!(current.starts_with(&format!("[\"{named_as}")), "{current}");
        assert!(!report.to_string().contains("hush"), "{report}");
    }
    // The value counts, and an option in the same argument keeps its meaning.
    let reasons = project.reasons_after(&["-Z", "one"], |_| ["-Z", "two"]);
    assert_eq!(reasons, ["options"]);
    let reasons = project.reasons_after(&["-rZone"], |_| ["-Zone"]);
    assert_eq!(reasons, ["cargo-profile"]);
    // A test name and how nextest reports are no inputs.
    let reasons = project.reasons_after(&[], |_| {
        [
            "a_test",
            "--no-fail-fast",
            "a_test",
            "-j",
            "2",
            "--color=never",
        ]
    });
    assert_eq!(reasons, [""; 0]);
}

// @mara verifies REQ-CONTEXT
// @mara verifies ADR-CONTEXT-INPUTS
#[test]
fn tests_from_an_earlier_build_are_an_error() {
    let project = Project::new();
    let root = project.root();
    project.publish(&root, None);
    let options = [
        "--archive-file",
        "--binaries-metadata",
        "--cargo-metadata",
        "--workspace-remap",
        "--target-dir-remap",
        "--build-dir-remap",
        "--extract-to",
    ];
    for option in options {
        let reason = project.error(&["--", option, "earlier"]);
        assert!(reason.contains(option), "{reason}");
    }

    // Discovery, and so collection, stops before it calls nextest.
    let nextest = Nextest {
        working_directory: root,
        environment: project.variables.clone(),
        common_args: vec!["--archive-file=earlier".into()],
        filter_args: vec![],
    };
    let error = nextest.discover().unwrap_err().to_string();
    assert!(error.contains("`--archive-file`"), "{error}");
    assert!(!project.dir.path().join("refused").exists());
}

// @mara verifies REQ-CONTEXT
// @mara verifies ADR-CONTEXT-INPUTS
#[test]
fn manifests_that_cargos_configuration_names_count() {
    let mut project = Project::new();
    let configurations = [
        (
            "patched",
            "[patch.crates-io]\npatched = { path = '../patched' }\n",
        ),
        (
            "leaf",
            "[patch.crates-io]\npatched = { path = '../patched' }\n",
        ),
        // Cargo searches this directory for packages.
        ("nested", "paths = ['../overrides']\n"),
    ];
    for (changed, configuration) in configurations {
        project.package("patched", "[dependencies]\nleaf = { path = '../leaf' }\n");
        for name in ["leaf", "overrides/group/nested"] {
            project.package(name, "[features]\nloud = []\n");
        }
        write(&project.root(), ".cargo/config.toml", configuration);
        let reasons = project.reasons_after(&[], |project| {
            match changed {
                "patched" => project.package(
                    changed,
                    &format!("{LOUD}[dependencies]\nleaf = {{ path = '../leaf' }}\n"),
                ),
                "nested" => project.package("overrides/group/nested", LOUD),
                _ => project.package(changed, LOUD),
            }
            []
        });
        assert_eq!(reasons, ["manifests"], "{changed}");
    }
}

// @mara verifies REQ-CONTEXT
// @mara verifies ADR-CARGO-METADATA
#[test]
fn a_path_dependency_behind_a_link_starts_where_cargo_starts_it() {
    let mut project = Project::new();
    project.package(
        "outside/near",
        "[dependencies]\nleaf = { path = '../leaf' }\n",
    );
    // The first is what Cargo builds. The second is beside the target of the link.
    for name in ["leaf", "outside/leaf"] {
        project.package(name, "[features]\nloud = []\n");
    }
    symlink("outside/near", project.dir.path().join("near")).unwrap();
    let uses = "[dependencies]\nnear = { path = '../near' }\n";
    write(&project.root(), "Cargo.toml", &format!("{MANIFEST}{uses}"));
    for (name, expected) in [("leaf", &["manifests"][..]), ("outside/leaf", &[])] {
        let reasons = project.reasons_after(&[], |project| {
            project.package(name, LOUD);
            []
        });
        assert_eq!(reasons, expected, "{name}");
    }
}

// @mara verifies REQ-CONTEXT
// @mara verifies ADR-CONTEXT-INPUTS
#[test]
fn a_relative_program_starts_from_the_file_that_names_it() {
    let mut project = Project::new();
    let root = project.root();
    let settings = [
        ("build.rustc-wrapper = 'tools/wrap'", "toolchain"),
        (
            "target.'cfg(target_os = \"linux\")'.linker = 'tools/wrap'",
            "toolchain",
        ),
        (
            "target.x86_64-unknown-linux-gnu.runner = 'tools/wrap --all'",
            "toolchain",
        ),
        (
            "target.x86_64-unknown-linux-gnu.runner = ['tools/wrap', 'b/c']",
            "toolchain",
        ),
        (
            "env.TOOL = { value = 'tools/wrap', relative = true }",
            "cargo-configuration",
        ),
    ];
    for (setting, input) in settings {
        for directory in ["one", "two"] {
            write(&root, format!("{directory}/.cargo/own.toml"), setting);
        }
        let reasons = project.reasons_after(&["--config", "one/.cargo/own.toml"], |_| {
            ["--config", "two/.cargo/own.toml"]
        });
        let expected = match input {
            "toolchain" => [input, "options"],
            _ => ["options", input],
        };
        assert_eq!(reasons, expected, "{setting}");
    }

    // A path in a variable starts from the working directory, which also names the current package.
    members(&project);
    project.set("RUSTC_WRAPPER", Some("tools/wrap"));
    let context = |member: &str| project.context(&root.join(member), &["--workspace"]);
    let (a, b) = (context("a"), context("b"));
    let differences = a.differences(&b);
    let names: Vec<_> = differences.iter().map(|found| &found.input).collect();
    assert_eq!(names, [&InputName::Toolchain, &InputName::Packages]);
    let wrapper = a.0[&InputName::Toolchain].to_string();
    assert!(wrapper.contains("<root>/a/tools/wrap"), "{wrapper}");
}

// @mara verifies REQ-CONTEXT
// @mara verifies ADR-CONTEXT-INPUTS
#[test]
fn a_setting_counts_unless_it_is_excluded() {
    let mut project = Project::new();
    let configure = |text: &'static str| {
        move |project: &mut Project| {
            write(&project.root(), ".cargo/config.toml", text);
            []
        }
    };
    let cases: [(&str, &[&str]); 7] = [
        ("[env]\nUNDECLARED = 'hush'\n", &["cargo-configuration"]),
        (
            "[unstable]\npanic-abort-tests = true\n",
            &["cargo-configuration"],
        ),
        ("[from-the-future]\nkey = 1\n", &["cargo-configuration"]),
        // An alias can stand for the command of a plugin such as nextest.
        ("[alias]\nx = 'build'\n", &["cargo-configuration"]),
        // A replaced source can hold another revision of a Git dependency, which has no checksum.
        (
            "[source.crates-io]\nreplace-with = 'mirror'\n\
             [source.mirror]\nregistry = 'sparse+https://example.com/'\n",
            &["cargo-configuration"],
        ),
        // The lockfile fixes the content of each registry crate, whatever address serves it.
        (
            "[registries.own]\nindex = 'https://example.com/index'\ntoken = 'hush'\n",
            &[],
        ),
        (
            "[build]\njobs = 3\nincremental = false\n[term]\nverbose = true\n\
             [net]\nretry = 5\n",
            &[],
        ),
    ];
    for (text, expected) in cases {
        write(&project.root(), ".cargo/config.toml", "");
        assert_eq!(project.reasons_after(&[], configure(text)), expected);
        let report = project.status(&project.root(), &[]);
        assert!(!report.to_string().contains("hush"), "{report}");
    }

    write(&project.root(), ".cargo/config.toml", "");
    for (name, value, expected) in [
        (
            "CARGO_UNSTABLE_PANIC_ABORT_TESTS",
            "true",
            &["cargo-configuration"][..],
        ),
        ("CARGO_BUILD_JOBS", "3", &[]),
        ("CARGO_BUILD_INCREMENTAL", "false", &[]),
        ("CARGO_INCREMENTAL", "0", &[]),
        (
            "CARGO_REGISTRIES_OWN_INDEX",
            "sparse+https://example.com/",
            &[],
        ),
        ("CARGO_TERM_COLOR", "never", &[]),
        ("CARGO_REGISTRIES_OWN_TOKEN", "hush", &[]),
        ("CARGO_PKG_NAME", "other", &[]),
    ] {
        let reasons = project.reasons_after(&[], |project| {
            project.set(name, Some(value));
            []
        });
        assert_eq!(reasons, expected, "{name}");
        project.set(name, None);
    }
}

// @mara verifies REQ-CONTEXT
// @mara verifies ADR-DECLARED-INPUTS
#[test]
fn a_relative_search_path_of_a_declared_program_is_an_error() {
    let mut project = Project::new();
    let path = project.variables[OsStr::new("PATH")].clone().unwrap();
    let path = path.into_string().unwrap();
    project.publish(&project.root(), None);
    // An entry after the program has no effect.
    project.set("PATH", Some(&format!("{path}:tools")));
    assert_eq!(project.reasons(&[]), [""; 0]);
    project.set("PATH", Some(&format!("tools:{path}")));
    let reason = project.error(&[]);
    for part in ["`tools`", "`solver`", "`runtime`"] {
        assert!(reason.contains(part), "{reason}");
    }
}

// @mara verifies REQ-CONTEXT
// @mara verifies REQ-PATH-BASE
#[test]
fn a_package_named_by_its_address_agrees_in_a_copied_checkout() {
    let context = || {
        let project = Project::new();
        let root = project.root();
        let package = format!("path+file://{}#app@0.1.0", root.display());
        project.context(
            &root,
            &["-p", &package, "--unknown", root.to_str().unwrap()],
        )
    };
    let (one, other) = (context(), context());
    assert_eq!(one.differences(&other), []);
    let packages = one.0[&InputName::Packages].to_string();
    assert_eq!(
        packages,
        r#"{"--package":["path+file://<root>#app@0.1.0"],"directory":""}"#
    );
}

// @mara verifies ADR-STATUS-STATES
// @mara verifies REQ-READ-ONLY
#[test]
fn a_missing_baseline_needs_no_current_inputs() {
    let mut project = Project::new();
    let root = project.root();
    // Not even a workspace that Cargo can read.
    write(&root, "Cargo.toml", "[package");
    let called = project.dir.path().join("called");
    let tool = project.dir.path().join("tool");
    program(
        tool.clone(),
        &format!(
            "#!/bin/sh\necho \"$*\" >> '{}'\nexit 97\n",
            called.display()
        ),
    );
    for name in ["CARGO", "RUSTC"] {
        project.set(name, tool.to_str());
    }
    for args in [
        &["--baseline", "none"][..],
        &["--baseline=none", "--", "--archive-file=a"],
    ] {
        assert_eq!(project.status(&root, args)["state"], "missing");
        assert!(!called.exists());
    }

    // Cargo names the workspace that holds the usual place, and nothing else runs.
    write(&root, "Cargo.toml", MANIFEST);
    let script = "#!/bin/sh\necho \"$1\" >> \"$CALLED\"\nPATH=\"$REAL_PATH\" exec cargo \"$@\"\n";
    program(tool.clone(), script);
    project.set("CALLED", called.to_str());
    project.set("RUSTC", Some("/nonexistent/rustc"));
    assert_eq!(project.status(&root, &[])["state"], "missing");
    assert_eq!(fs::read_to_string(&called).unwrap(), "metadata\n");
}

// @mara verifies REQ-STATUS
#[test]
fn a_baseline_is_found_beside_another_manifest() {
    let project = Project::new();
    let root = project.root();
    project.publish(&root, None);
    let elsewhere = project.dir.path().join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    let report = project.status(&elsewhere, &["--", "--manifest-path", "../ws/Cargo.toml"]);
    assert_eq!(report["state"], "usable", "{report}");
    let file = format!("--baseline={}", root.join(DEFAULT_PATH).display());
    assert_eq!(project.reasons(&[&file]), [""; 0]);
    fs::remove_file(root.join("Cargo.lock")).unwrap();
    let report = project.status(&root, &[]);
    assert_eq!(named(&report), ["lockfile"]);
    assert_eq!(report["reasons"][0]["current"], "missing");
}

// @mara verifies REQ-CONTEXT
// @mara verifies ADR-CONTEXT-INPUTS
#[test]
fn the_configuration_of_a_setup_script_counts() {
    let project = Project::new();
    let configure = |command: &str| {
        let text = format!(
            "experimental = ['setup-scripts']\n[scripts.setup.seed]\ncommand = '{command}'\n\
             [[profile.default.scripts]]\nfilter = 'all()'\nsetup = 'seed'\n"
        );
        write(&project.root(), ".config/nextest.toml", &text);
    };
    configure("tools/seed");
    let before = project.context(&project.root(), &[]);
    configure("tools/seed --more");
    let after = project.context(&project.root(), &[]);
    let differences = before.differences(&after);
    let names: Vec<_> = differences.iter().map(|found| &found.input).collect();
    assert_eq!(names, [&InputName::NextestProfile]);
}

// @mara verifies REQ-CONTEXT
// @mara verifies ADR-CONTEXT-INPUTS
#[test]
fn where_a_setting_comes_from_counts() {
    let mut project = Project::new();
    let root = project.root();
    let setting = "profile.test.debug-assertions = true";
    write(&root, ".cargo/config.toml", setting);
    // The variable overrides the file, and `--config` overrides the variable.
    project.set("CARGO_PROFILE_TEST_DEBUG_ASSERTIONS", Some("false"));
    let reasons = project.reasons_after(&[], |_| ["--config=profile.test.debug-assertions=true"]);
    assert_eq!(reasons, ["options"]);

    // The same for a file that the option names, and for one that this file includes.
    write(
        &root,
        "own.toml",
        "include = [{ path = 'more/a.toml' }, { path = 'none.toml', optional = true }]\n",
    );
    for file in ["own.toml", "more/a.toml", "more/b.toml"] {
        write(&root, "more/a.toml", "include = ['b.toml']\n");
        write(&root, "more/b.toml", "");
        let before = fs::read_to_string(root.join(file)).unwrap();
        let reasons = project.reasons_after(&["--config", "own.toml"], |project| {
            write(&project.root(), file, &format!("{before}{setting}\n"));
            ["--config", "own.toml"]
        });
        assert_eq!(reasons, ["options"], "{file}");
        write(&root, file, &before);
    }
}

// @mara verifies REQ-CONTEXT
// @mara verifies ADR-CONTEXT-INPUTS
#[test]
fn an_empty_table_counts() {
    let mut project = Project::new();
    let reasons = project.reasons_after(&[], |project| {
        // This replaces the build script of a package with `links = "helper"`.
        let text = "[target.x86_64-unknown-linux-gnu.helper]\n";
        write(&project.root(), ".cargo/config.toml", text);
        []
    });
    assert_eq!(reasons, ["cargo-configuration"]);
}

// @mara verifies REQ-CONTEXT
// @mara verifies ADR-CONTEXT-INPUTS
// @mara verifies ADR-DECLARED-INPUTS
#[test]
fn a_path_through_a_link_is_not_shortened() {
    let mut project = Project::new();
    let root = project.root();
    fs::create_dir_all(root.join("other/sub")).unwrap();
    symlink("other/sub", root.join("link")).unwrap();
    let triple = "target.x86_64-unknown-linux-gnu";
    let settings = [
        ("build.rustc-wrapper = 'PATH'".to_owned(), "toolchain"),
        (format!("{triple}.linker = 'PATH'"), "toolchain"),
        (format!("{triple}.runner = 'PATH --all'"), "toolchain"),
        (
            "env.DECLARED = { value = 'PATH', relative = true }".into(),
            "env:DECLARED",
        ),
    ];
    for (setting, input) in settings {
        let configure = |path: &str| {
            let text = setting.replace("PATH", path);
            write(&root, ".cargo/config.toml", &text);
        };
        configure("./tool");
        let reasons = project.reasons_after(&[], |_| {
            configure("link/../tool");
            []
        });
        assert!(reasons.iter().any(|name| name == input), "{setting}");
    }
    fs::remove_file(root.join(".cargo/config.toml")).unwrap();
    project.set("RUSTC_WRAPPER", Some("./tool"));
    let reasons = project.reasons_after(&[], |project| {
        project.set("RUSTC_WRAPPER", Some("link/../tool"));
        []
    });
    assert_eq!(reasons, ["toolchain"]);
}

// @mara verifies REQ-CONTEXT
// @mara verifies ADR-CONTEXT-INPUTS
#[test]
fn an_override_with_the_old_name_of_the_package_table_counts() {
    let mut project = Project::new();
    let root = project.root();
    let manifest = "[project]\nname = 'old'\nversion = '0.1.0'\n";
    write(&root, ".cargo/config.toml", "paths = ['../overrides']\n");
    write(project.dir.path(), "overrides/old/Cargo.toml", manifest);
    write(project.dir.path(), "overrides/old/src/lib.rs", "");
    let reasons = project.reasons_after(&[], |project| {
        let text = format!("{manifest}{LOUD}");
        write(project.dir.path(), "overrides/old/Cargo.toml", &text);
        []
    });
    assert_eq!(reasons, ["manifests"]);
}

// @mara verifies REQ-CONTEXT
// @mara verifies ADR-CONTEXT-INPUTS
#[test]
fn a_value_that_ripple_does_not_know_is_digested_under_its_name() {
    const SECRET: &str = "demo-secret";
    let mut project = Project::new();
    let root = project.root();
    let option = format!("from-the-future.option='{SECRET}'");
    let tracer = format!("env COOKIE={SECRET}");
    let args = ["--config", &option, "--tracer", &tracer];
    let file = format!(
        "[from-the-future]\nkey = '{SECRET}'\n[profile.test]\ntoken = '{SECRET}'\n\
         [target.x86_64-unknown-linux-gnu.helper]\nlinker = '{SECRET}'\n"
    );
    let variables = [
        ("RUSTC_PRIVATE_TOKEN", "toolchain"),
        ("RUSTC_PRIVATE_LINKER", "toolchain"),
        ("CARGO_PROFILE_TEST_TOKEN", "cargo-profile"),
        ("CARGO_PRIVATE_RUSTFLAGS", "cargo-configuration"),
    ];
    project.publish(&root, None);
    write(&root, ".cargo/config.toml", &file);
    for (name, _) in variables {
        project.set(name, Some(SECRET));
    }
    let report = project.status(&root, &[&["--"], &args[..]].concat());
    let reasons = report["reasons"].as_array().unwrap();
    let names = [
        ("options", "--config"),
        ("options", "--tracer"),
        ("cargo-configuration", "from-the-future.key"),
        ("cargo-configuration", "helper.linker"),
        ("cargo-profile", "profile.test.token"),
    ];
    let variables = variables.map(|(name, input)| (input, name));
    for (input, name) in names.into_iter().chain(variables) {
        let reason = reasons.iter().find(|reason| reason["input"] == input);
        let current = text(&reason.unwrap()["current"]);
        assert!(current.contains(name), "{name} in {current}");
    }
    assert!(!report.to_string().contains(SECRET), "{report}");

    let baseline = baseline(&root, project.context(&root, &args), None);
    let file = project.dir.path().join("own.sqlite");
    publish(&file, &baseline, None).unwrap();
    let bytes = fs::read(file).unwrap();
    let mut windows = bytes.windows(SECRET.len());
    assert!(!windows.any(|window| window == SECRET.as_bytes()));
}

// @mara verifies ADR-CONTEXT-INPUTS
// @mara verifies ADR-STATUS-STATES
#[test]
fn an_error_of_cargo_does_not_repeat_a_config_argument() {
    let project = Project::new();
    let root = project.root();
    project.publish(&root, None);
    // Cargo fails to parse the value and prints it.
    let args = ["--", "--config", "env.COOKIE=demo-secret"];
    let report = project.status(&root, &args);
    let reason = text(&report["failure"]["reason"]);
    for part in ["cargo metadata", "exit status: 101", "same command"] {
        assert!(reason.contains(part), "{reason}");
    }
    assert!(!report.to_string().contains("demo-secret"), "{report}");

    // Only the second command fails here.
    let cargo = project.dir.path().join("bin/cargo");
    let failing = "#!/bin/sh\ncase \"$*\" in *'config get'*) echo \"$*\" >&2; exit 7 ;; esac\n";
    let script = CARGO.replacen("#!/bin/sh\n", failing, 1);
    program(cargo, &script);
    let args = ["--", "--config=env.COOKIE='demo-secret'"];
    let report = project.status(&root, &args);
    let reason = text(&report["failure"]["reason"]);
    for part in ["cargo config get", "exit status: 7", "same command"] {
        assert!(reason.contains(part), "{reason}");
    }
    assert!(!report.to_string().contains("demo-secret"), "{report}");
    // Without such an argument, the message helps.
    let reason = project.error(&[]);
    assert!(reason.contains("-Zunstable-options config get"), "{reason}");
}

// @mara verifies ADR-CONTEXT-INPUTS
// @mara verifies ADR-STATUS-STATES
#[test]
fn a_pipe_in_place_of_a_file_is_an_error() {
    let project = Project::new();
    let root = project.root();
    project.publish(&root, None);
    for name in ["Cargo.lock", ".config/nextest.toml"] {
        let path = root.join(name);
        let content = fs::read(&path).unwrap();
        fs::remove_file(&path).unwrap();
        let made = Command::new("mkfifo").arg(&path).status().unwrap();
        assert!(made.success());
        // A reader would get the content and no error, so this test fails without waiting.
        let writer = std::thread::spawn({
            let (path, content) = (path.clone(), content.clone());
            move || fs::write(path, content)
        });
        let reason = project.error(&[]);
        // Let the writer go, which waits for a reader.
        let mut reader = fs::OpenOptions::new();
        reader.read(true).custom_flags(NONBLOCK);
        drop(reader.open(&path).unwrap());
        let _ = writer.join().unwrap();
        assert!(reason.contains(name), "{reason}");
        assert!(reason.contains("not a regular file"), "{reason}");
        fs::remove_file(&path).unwrap();
        fs::write(&path, content).unwrap();
    }
    assert_eq!(project.reasons(&[]), [""; 0]);
}

// @mara verifies REQ-STATUS
// @mara verifies ADR-STATUS-STATES
#[test]
fn a_damaged_repository_is_an_error_and_one_without_a_commit_is_not() {
    let project = Project::new();
    let root = project.root();
    let head = git(&root, &["rev-parse", "HEAD"]);
    let branch = git(&root, &["symbolic-ref", "HEAD"]);
    project.publish(&root, None);

    let object = root.join(format!(".git/objects/{}/{}", &head[..2], &head[2..]));
    let content = fs::read(&object).unwrap();
    fs::remove_file(&object).unwrap();
    project.error(&[]);
    fs::write(&object, content).unwrap();
    let branch = root.join(".git").join(branch);
    fs::write(&branch, "damaged\n").unwrap();
    project.error(&[]);

    fs::write(&branch, format!("{head}\n")).unwrap();
    // Only a branch can lack its first commit.
    let symbolic = root.join(".git/HEAD");
    let named = fs::read(&symbolic).unwrap();
    fs::write(&symbolic, "ref: refs/tags/no-tag\n").unwrap();
    project.error(&[]);
    fs::write(&symbolic, named).unwrap();
    git(&root, &["checkout", "-q", "--orphan", "new"]);
    let report = project.status(&root, &[]);
    assert_eq!(report["state"], "usable", "{report}");
    assert_eq!(report["current_revision"], Json::Null);
}

// @mara verifies REQ-CONTEXT
// @mara verifies ADR-CONTEXT-INPUTS
#[test]
fn another_version_of_cargo_counts() {
    let mut project = Project::new();
    let reasons = project.reasons_after(&[], |project| {
        let other = "#!/bin/sh\n[ \"$*\" = -V ] && { echo 'cargo 9.9.9'; exit; }\n";
        let script = CARGO.replacen("#!/bin/sh\n", other, 1);
        program(project.dir.path().join("bin/cargo"), &script);
        []
    });
    assert_eq!(reasons, ["toolchain"]);
}
