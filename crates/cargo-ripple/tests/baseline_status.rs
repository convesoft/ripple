//! Runs `cargo ripple status` on published baselines. Every run goes through a `cargo` and a
//! `rustc` that refuse to build or list tests, and leaves the baseline's directory untouched.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

use cargo_ripple::PackageName;
use cargo_ripple::baseline::store::{DEFAULT_PATH, publish};
use cargo_ripple::baseline::{
    Baseline, Context, Gap, Gaps, Hits, InputName, Refresh, Revision, TestCoverage, TestEvidence,
    Value,
};
use cargo_ripple::build::ArtifactId;
use cargo_ripple::config::Workspace;
use cargo_ripple::items::workspace::{PathBase, WorkspaceSnapshot};
use cargo_ripple::nextest::{Nextest, TestBinaryId, TestId};
use serde_json::{Value as Json, json};
use tempfile::TempDir;

const RIPPLE: &str = env!("CARGO_BIN_EXE_cargo-ripple");

/// Records each call and refuses all but the ones that only read.
const CARGO: &str = r#"#!/bin/sh
echo "cargo $*" >> "$CALLS"
case "$*" in
    "metadata --no-deps "* | "-Zunstable-options config get "* | "nextest --version") ;;
    *) echo "refused: cargo $*" >&2; exit 97 ;;
esac
PATH="$REAL_PATH" exec cargo "$@"
"#;
const RUSTC: &str = r#"#!/bin/sh
echo "rustc $*" >> "$CALLS"
[ "$*" = "-vV" ] || { echo "refused: rustc $*" >&2; exit 97; }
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

fn write(path: impl AsRef<Path>, text: &str) {
    let path = path.as_ref();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn program(path: PathBuf, text: &str) {
    write(&path, text);
    fs::set_permissions(path, Permissions::from_mode(0o755)).unwrap();
}

fn git(directory: &Path, arguments: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(directory)
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args(arguments)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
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
        write(root.join("Cargo.toml"), MANIFEST);
        write(root.join("Cargo.lock"), "version = 4\n");
        write(root.join("src/lib.rs"), "#[test] fn passes() {}\n");
        write(root.join("data/table.bin"), "1");
        write(root.join(".gitignore"), "target/\n");
        write(
            root.join(".config/nextest.toml"),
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
        let calls = dir.path().join("calls").into_os_string();
        for (name, value) in [("PATH", path), ("REAL_PATH", real), ("CALLS", calls)] {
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
    fn context(&self, directory: &Path) -> Context {
        let nextest = Nextest {
            working_directory: directory.into(),
            environment: self.variables.clone(),
            common_args: vec![],
            filter_args: vec![],
        };
        let workspace = Workspace::read(&nextest).unwrap();
        let base = PathBase::of(&workspace.root).unwrap();
        let mut context = Context::current(&nextest, &workspace, &base.root).unwrap();
        let build = Value::digest_of(fs::read(RIPPLE).unwrap());
        let own = context.0.insert(InputName::CollectorBuild, build.clone());
        assert_ne!(own, Some(build));
        context
    }

    /// Publish a baseline of the workspace at `directory` in its usual place.
    fn publish(&self, directory: &Path, revision: Option<Revision>) -> String {
        let baseline = baseline(directory, self.context(directory), revision);
        let file = directory.join(DEFAULT_PATH);
        publish(&file, &baseline, None).unwrap().to_string()
    }

    /// Inspect the workspace and return the report. The baseline's directory must stay as it was.
    fn status(&self, directory: &Path, args: &[&str]) -> Json {
        let calls = self.dir.path().join("calls");
        fs::write(&calls, "").unwrap();
        let store = directory.join(DEFAULT_PATH);
        let store = store.parent().unwrap();
        let before = listing(store);
        let mut command = Command::new(RIPPLE);
        command.args(["ripple", "status", "--json"]).args(args);
        command.current_dir(directory);
        for (name, value) in &self.variables {
            match value {
                Some(value) => command.env(name, value),
                None => command.env_remove(name),
            };
        }
        let output = command.output().unwrap();
        assert_eq!(before, listing(store));
        let calls = fs::read_to_string(calls).unwrap();
        assert!(calls.starts_with("cargo metadata --no-deps "), "{calls}");
        assert!(!directory.join("target/debug").exists());

        let report: Json = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(
            (&report["report"], &report["version"]),
            (&json!("status"), &json!(1))
        );
        let status = if report["outcome"] == "success" { 0 } else { 1 };
        assert_eq!(output.status.code(), Some(status), "{report}");
        assert_eq!(report["failure"].is_null(), status == 0, "{report}");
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

/// The directory itself comes first. Its time also shows a file that existed only for a moment.
fn listing(directory: &Path) -> Vec<(PathBuf, u64, SystemTime, Option<Vec<u8>>)> {
    let Ok(entries) = fs::read_dir(directory) else {
        return vec![];
    };
    let mut paths: Vec<_> = entries.map(|entry| entry.unwrap().path()).collect();
    paths.push(directory.into());
    paths.sort();
    let entry = |path: PathBuf| {
        let metadata = fs::metadata(&path).unwrap();
        let bytes = fs::read(&path).ok();
        (path, metadata.len(), metadata.modified().unwrap(), bytes)
    };
    paths.into_iter().map(entry).collect()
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
    let snapshot = WorkspaceSnapshot::capture(directory, None).unwrap();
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
            "format": 1,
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
        "features",
        "compiler-flags",
        "cargo-profile",
        "nextest-profile",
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
        write(
            bare.join(file),
            &fs::read_to_string(root.join(file)).unwrap(),
        );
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
    let snapshot = WorkspaceSnapshot::capture(&bare, None).unwrap();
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
    let args = ["--", "--test-threads", "4", "--retries=2", "-j1"];
    assert_eq!(project.reasons(&args), [""; 0]);
    let configuration = root.join(".config/nextest.toml");
    write(&configuration, "[profile.default]\ntest-threads = 9\n");
    assert_eq!(project.reasons(&[]), [""; 0]);

    // A path rule and the layout of a manifest do not reach the build either.
    let rule = "[[package.metadata.ripple.rule]]\npaths = ['a']\nfilterset = 'all()'\n";
    write(
        root.join("Cargo.toml"),
        &format!("# Comment\n{MANIFEST}{rule}"),
    );
    assert_eq!(project.reasons(&[]), [""; 0]);

    // The rest of the profile counts.
    write(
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

    let requests: [(&[&str], &str); 6] = [
        (&["--target", "aarch64-unknown-linux-gnu"], "target"),
        (&["-F", "slow"], "features"),
        (&["--no-default-features"], "features"),
        (&["-r"], "cargo-profile"),
        (&["-P", "ci"], "nextest-profile"),
        (
            &["--config", "build.rustflags=['-Cdebuginfo=0']"],
            "compiler-flags",
        ),
    ];
    for (args, input) in requests {
        let args = [&["--"], args].concat();
        assert_eq!(project.reasons(&args), [input], "{args:?}");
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
        ("CARGO_PROFILE_DEV_OPT_LEVEL", Some("1"), "cargo-profile"),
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
    assert_eq!(seen[4], "rustc 9.9.9");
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
        (
            root.join("Cargo.lock"),
            "version = 4\n# x\n".into(),
            "lockfile",
        ),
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
    write(root.join("data/table.bin"), "1");

    // A new declaration has no value in the baseline.
    let declared = MANIFEST.replace("[\"DECLARED\"]", "[\"DECLARED\", \"NEW\"]");
    write(root.join("Cargo.toml"), &declared);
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
    let mut refreshed = baseline(&root, project.context(&root), Some(b.clone()));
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
        // `user_version` in the header of the SQLite format.
        let mut bytes = intact.clone();
        bytes[60..64].copy_from_slice(&7_u32.to_be_bytes());
        bytes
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
            root.join("Cargo.toml"),
            &format!("{}{declaration}\n", &MANIFEST[..start]),
        );
        let report = project.status(&root, &[]);
        assert_eq!(report["failure"]["previous_baseline"], "unverified");
        let reason = text(&report["failure"]["reason"]);
        assert!(reason.contains(named), "{reason}");
    }
}
