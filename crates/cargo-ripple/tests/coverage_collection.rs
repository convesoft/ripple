//! Collects coverage from disposable workspaces with the real Cargo, nextest and LLVM tools.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use cargo_ripple::PackageName;
use cargo_ripple::baseline::{Gap, Gaps, TestCoverage};
use cargo_ripple::build::{ArtifactId, BuildConfig, BuildOptions, BuildOutput};
use cargo_ripple::collection::{
    AttemptCoverage, AttemptId, CollectError, Collection, Coverage, RunMismatch, collect,
};
use cargo_ripple::items::changes::SourceChanges;
use cargo_ripple::items::rust::RustSource;
use cargo_ripple::items::workspace::WorkspaceSnapshot;
use cargo_ripple::items::{ItemId, SourcePath};
use cargo_ripple::nextest::{Nextest, TestBinaryId, TestId};

struct Project {
    _scratch: tempfile::TempDir,
    base: PathBuf,
    environment: BTreeMap<OsString, OsString>,
}

impl Project {
    fn new() -> Self {
        let scratch = tempfile::tempdir().unwrap();
        let base = scratch.path().canonicalize().unwrap();
        // Drop what the outer Cargo and nextest set, except the choice of toolchain.
        let mut environment: BTreeMap<_, _> = std::env::vars_os()
            .filter(|(name, _)| {
                let name = name.to_string_lossy();
                name == "CARGO"
                    || !["CARGO", "NEXTEST", "RUSTC", "RUSTFLAGS", "LLVM_", "GIT_"]
                        .iter()
                        .any(|prefix| name.starts_with(prefix))
            })
            .collect();
        environment.insert("CARGO_HOME".into(), base.join("cargo-home").into());
        environment.insert("SCRATCH".into(), base.clone().into());
        Self {
            _scratch: scratch,
            base,
            environment,
        }
    }

    fn write(&self, path: &str, content: &str) {
        let path = self.base.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn script(&self, path: &str, content: &str) -> PathBuf {
        self.write(path, content);
        let path = self.base.join(path);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn build(&self, args: &[&str]) -> Built {
        let config = BuildConfig::prepare(BuildOptions {
            directory: self.base.join("ws"),
            environment: self.environment.clone(),
            manifest_path: None,
            global_args: vec!["--offline".into()],
            ripple: env!("CARGO_BIN_EXE_cargo-ripple").into(),
        })
        .unwrap();
        let output = config.build(args).unwrap();
        Built {
            root: self.base.join("ws"),
            config,
            output,
        }
    }
}

struct Built {
    root: PathBuf,
    config: BuildConfig,
    output: BuildOutput,
}

impl Built {
    fn nextest(&self, common_args: &[&str]) -> Nextest {
        let args: Vec<_> = common_args.iter().map(Into::into).collect();
        self.config.nextest(&args, &[])
    }

    /// Discover the suite and collect the named tests from it.
    fn collect(
        &self,
        nextest: &Nextest,
        tests: &[TestId],
        run_args: &[&str],
    ) -> Result<Collection, CollectError> {
        let suite = nextest.discover().unwrap();
        let plan = suite.plan(tests);
        assert_eq!(plan.tests().len(), tests.len());
        let run_args: Vec<_> = run_args.iter().map(Into::into).collect();
        let result = collect(&self.config, &self.output, &self.root, &plan, &run_args);
        let left: Vec<_> = fs::read_dir(self.root.join("target/ripple"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .filter(|name| name.to_string_lossy().starts_with("collect-"))
            .collect();
        assert!(left.is_empty(), "collection left {left:?}");
        result
    }
}

fn package(name: &str, rest: &str) -> String {
    format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n{rest}")
}

fn test(binary: &str, name: &str) -> TestId {
    TestId {
        binary: TestBinaryId {
            package: PackageName("app".into()),
            nextest_id: format!("app::{binary}"),
        },
        name: name.into(),
    }
}

fn item(path: &str, name: &str) -> ItemId {
    ItemId {
        source: SourcePath::new(path).unwrap(),
        qualified_name: name.into(),
    }
}

fn items(names: &[(&str, &str)]) -> BTreeSet<ItemId> {
    names.iter().map(|(path, name)| item(path, name)).collect()
}

fn recorded(attempt: &AttemptCoverage) -> &Coverage {
    match attempt {
        AttemptCoverage::Recorded(coverage) => coverage,
        other => panic!("{other:?}"),
    }
}

fn mismatch(result: Result<Collection, CollectError>) -> (RunMismatch, String) {
    match result {
        Err(CollectError::Mismatch(mismatch)) => {
            let message = mismatch.to_string();
            (*mismatch, message)
        }
        other => panic!("{other:?}"),
    }
}

const PROGRAM: &str = "\
fn read() -> u32 {
    shared() + 1
}

fn rename() -> u32 {
    shared() + 2
}

fn shared() -> u32 {
    engine::in_library()
}

fn main() {
    let result = match std::env::args().nth(1).as_deref() {
        Some(\"read\") => read(),
        _ => rename(),
    };
    println!(\"{result}\");
}
";
const MAIN: &str = "app/src/main.rs";
const CALLS: &str = "app/tests/calls.rs";

/// `app` links the shared library `engine`. Its tests start the `app` executable.
fn program_workspace() -> Project {
    let project = Project::new();
    project.write(
        "ws/Cargo.toml",
        "[workspace]\nresolver = \"3\"\nmembers = [\"app\", \"engine\"]\n",
    );
    project.write(
        "ws/engine/Cargo.toml",
        &package("engine", "[lib]\ncrate-type = [\"dylib\"]\n"),
    );
    project.write(
        "ws/engine/src/lib.rs",
        "pub fn in_library() -> u32 { 1 }\npub fn unused() -> u32 { 2 }\n",
    );
    project.write(
        "ws/app/Cargo.toml",
        &package("app", "[dependencies]\nengine = { path = \"../engine\" }\n"),
    );
    project.write("ws/app/src/main.rs", PROGRAM);
    project.write(
        "ws/app/tests/calls.rs",
        r##"use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

fn start(program: impl Into<PathBuf>, action: &str) {
    assert!(Command::new(program.into()).arg(action).status().unwrap().success());
}

/// Return once both tests are running.
fn meet(own: &str, other: &str) {
    let scratch = PathBuf::from(std::env::var_os("SCRATCH").unwrap());
    std::fs::write(scratch.join(own), "").unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    while !scratch.join(other).exists() {
        assert!(Instant::now() < deadline, "the tests did not overlap");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn test_read() {
    meet("read", "rename");
    start(env!("CARGO_BIN_EXE_app"), "read");
}

#[test]
fn test_rename() {
    meet("rename", "read");
    start(env!("CARGO_BIN_EXE_app"), "rename");
}

#[test]
fn copied() {
    let copy = PathBuf::from(std::env::var_os("SCRATCH").unwrap()).join("another name");
    std::fs::copy(env!("CARGO_BIN_EXE_app"), &copy).unwrap();
    start(copy, "read");
}

#[test]
fn library() {
    assert_eq!(engine::in_library(), 1);
}

#[test]
fn retried() {
    if std::env::var("NEXTEST_ATTEMPT").unwrap() == "1" {
        start(env!("CARGO_BIN_EXE_app"), "read");
        panic!("the first attempt fails");
    }
    start(env!("CARGO_BIN_EXE_app"), "rename");
}

#[test]
fn replaced() {
    panic!("{}", Command::new("true").exec());
}

#[test]
fn child_then_replaced() {
    start(env!("CARGO_BIN_EXE_app"), "read");
    replaced();
}

#[test]
fn helper() {}

#[test]
fn read() {
    // The child hits app::read. The replacement loses calls::read.
    start(env!("CARGO_BIN_EXE_app"), "read");
    self_exec();
}

#[test]
fn rename() {
    // The test hits calls::rename. The child never runs app::rename.
    start(env!("CARGO_BIN_EXE_app"), "read");
}

#[test]
fn self_exec() {
    assert_eq!(engine::in_library(), 1);
    // The replacement keeps both the PID and the build ID.
    let mut replacement = Command::new(std::env::current_exe().unwrap());
    panic!("{}", replacement.args(["--exact", "helper"]).exec());
}

#[test]
fn same_binary_child_then_replaced() {
    let child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "helper"])
        .status()
        .unwrap();
    assert!(child.success());
    // The child has the right build ID. The program below has the right PID.
    // Neither wrote the parent test's profile.
    panic!("{}", Command::new(env!("CARGO_BIN_EXE_app")).arg("read").exec());
}

/// Write a profile next to the ones of this attempt.
fn add_profile(content: &str) {
    let pattern = PathBuf::from(std::env::var_os("LLVM_PROFILE_FILE").unwrap());
    std::fs::write(pattern.with_file_name("added.profraw"), content).unwrap();
}

#[test]
fn empty_profile() {
    add_profile("");
}

#[test]
fn garbled_profile() {
    add_profile("garbled");
}

/// Every profile that this process ID wrote. The program and its library write one each.
fn profiles(pid: u32) -> Vec<PathBuf> {
    let pattern = PathBuf::from(std::env::var_os("LLVM_PROFILE_FILE").unwrap());
    let found: Vec<_> = std::fs::read_dir(pattern.parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name().unwrap().to_str().unwrap().starts_with(&format!("{pid}-"))
        })
        .collect();
    assert!(!found.is_empty());
    found
}

/// Leave what a child leaves if it dies while it writes its profiles.
fn start_truncated(action: &str) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_app")).arg(action).spawn().unwrap();
    assert!(child.wait().unwrap().success());
    for path in profiles(child.id()) {
        let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_len(file.metadata().unwrap().len() / 2).unwrap();
    }
}

#[test]
fn restrictive_umask() {
    use std::os::unix::fs::PermissionsExt;
    let mut child = Command::new("sh")
        .args(["-c", "umask 0777; exec \"$0\" read", env!("CARGO_BIN_EXE_app")])
        .spawn()
        .unwrap();
    assert!(child.wait().unwrap().success());
    for path in profiles(child.id()) {
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0);
    }
}

#[test]
fn mixed_children() {
    start_truncated("read");
    start(env!("CARGO_BIN_EXE_app"), "rename");
}

#[test]
fn failing_with_truncated_child() {
    mixed_children();
    panic!("the test itself fails");
}

#[test]
fn only_truncated() {
    start_truncated("read");
    replaced();
}

#[test]
fn only_empty() {
    add_profile("");
    replaced();
}

#[test]
fn symbolic_link() {
    let scratch = PathBuf::from(std::env::var_os("SCRATCH").unwrap());
    let pattern = PathBuf::from(std::env::var_os("LLVM_PROFILE_FILE").unwrap());
    std::os::unix::fs::symlink(
        scratch.join("symbolic"),
        pattern.with_file_name("link.profraw"),
    )
    .unwrap();
    for name in ["profiles", "merged.profdata"] {
        let link = pattern.with_file_name(name);
        std::os::unix::fs::symlink(scratch.join("notes"), link).unwrap();
    }
}

#[test]
fn hard_link() {
    let scratch = PathBuf::from(std::env::var_os("SCRATCH").unwrap());
    let pattern = PathBuf::from(std::env::var_os("LLVM_PROFILE_FILE").unwrap());
    std::fs::hard_link(scratch.join("hard"), pattern.with_file_name("link.profraw")).unwrap();
}

/// The profile of this process follows the link too.
#[test]
fn replaced_directory() {
    use std::os::unix::fs::PermissionsExt;
    let moved = PathBuf::from(std::env::var_os("SCRATCH").unwrap()).join("moved");
    let pattern = PathBuf::from(std::env::var_os("LLVM_PROFILE_FILE").unwrap());
    let directory = pattern.parent().unwrap();
    std::fs::rename(directory, &moved).unwrap();
    std::os::unix::fs::symlink(&moved, directory).unwrap();
    let private = moved.join("private.profraw");
    std::fs::write(&private, "private").unwrap();
    std::fs::set_permissions(private, std::fs::Permissions::from_mode(0o0)).unwrap();
}

/// Moves the profiles of the child away. This process then writes into a new directory.
#[test]
fn renamed_directory() {
    start(env!("CARGO_BIN_EXE_app"), "read");
    let pattern = PathBuf::from(std::env::var_os("LLVM_PROFILE_FILE").unwrap());
    let directory = pattern.parent().unwrap();
    std::fs::rename(directory, directory.with_file_name("renamed.json")).unwrap();
}

/// Removes the profiles of the child. This process then writes into a new directory, which the
/// file system can give the same inode number.
#[test]
fn removed_directory() {
    start(env!("CARGO_BIN_EXE_app"), "read");
    let pattern = PathBuf::from(std::env::var_os("LLVM_PROFILE_FILE").unwrap());
    std::fs::remove_dir_all(pattern.parent().unwrap()).unwrap();
}

/// Other users cannot reach the profiles or Ripple's copies of them.
#[test]
fn private_session() {
    use std::os::unix::fs::PermissionsExt;
    let pattern = PathBuf::from(std::env::var_os("LLVM_PROFILE_FILE").unwrap());
    let session = pattern.ancestors().nth(3).unwrap();
    assert!(session.join("settings.json").exists());
    assert_eq!(session.metadata().unwrap().permissions().mode() & 0o777, 0o700);
}

/// Another directory takes the place of this attempt's. This process then writes into it.
#[test]
fn exchanged_directory() {
    let scratch = PathBuf::from(std::env::var_os("SCRATCH").unwrap());
    let pattern = PathBuf::from(std::env::var_os("LLVM_PROFILE_FILE").unwrap());
    let directory = pattern.parent().unwrap();
    std::fs::rename(directory, scratch.join("original")).unwrap();
    std::fs::rename(scratch.join("other"), directory).unwrap();
}

#[test]
fn stray_entries() {
    let pattern = PathBuf::from(std::env::var_os("LLVM_PROFILE_FILE").unwrap());
    let beside = |name: &str| pattern.parent().unwrap().with_file_name(name);
    std::fs::write(beside("text.json"), "not a record").unwrap();
    std::os::unix::fs::symlink("missing", beside("link.json")).unwrap();
    assert!(Command::new("mkfifo").arg(beside("pipe.json")).status().unwrap().success());
}

/// The parent's profile is intact. Those of the child are cut short. `late` holds complete ones.
#[test]
fn late_child() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_app")).arg("read").spawn().unwrap();
    assert!(child.wait().unwrap().success());
    let late = PathBuf::from(std::env::var_os("SCRATCH").unwrap()).join("late");
    std::fs::create_dir(&late).unwrap();
    for path in profiles(child.id()) {
        std::fs::copy(&path, late.join(path.file_name().unwrap())).unwrap();
        let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.set_len(file.metadata().unwrap().len() / 2).unwrap();
    }
}

/// Start a child whose profiles have this text before their usual names.
fn start_with_prefix(prefix: &[u8]) {
    use std::os::unix::ffi::OsStrExt;
    let pattern = PathBuf::from(std::env::var_os("LLVM_PROFILE_FILE").unwrap());
    let name = [prefix, b"%p-%m.profraw"].concat();
    let pattern = pattern.with_file_name(std::ffi::OsStr::from_bytes(&name));
    let status = Command::new(env!("CARGO_BIN_EXE_app"))
        .arg("read")
        .env("LLVM_PROFILE_FILE", pattern)
        .status();
    assert!(status.unwrap().success());
}

macro_rules! prefixes {
    ($($name:ident: $prefix:expr;)*) => {
        $(#[test] fn $name() { start_with_prefix($prefix); })*
    };
}
prefixes! {
    name_comment: b"#";
    name_spaces: b" \t";
    name_newline: b"first\n#second";
    name_weight: b"1,";
    name_option: b"--";
    name_bytes: b"\xff";
}

#[test]
fn name_extension_only() {
    let pattern = PathBuf::from(std::env::var_os("LLVM_PROFILE_FILE").unwrap());
    std::fs::write(pattern.with_file_name(".profraw"), "").unwrap();
}

#[test]
fn outdated_program() {
    start(PathBuf::from(std::env::var_os("SCRATCH").unwrap()).join("outdated"), "read");
}

macro_rules! define {
    ($name:ident) => {
        fn $name() {}
    };
}
define!(generated);

#[test]
fn environment() {
    generated();
    assert_eq!(std::env::var_os("RUSTC_WRAPPER"), std::env::var_os("EXPECTED_WRAPPER"));
}
"##,
    );
    project
}

fn app() -> ArtifactId {
    ArtifactId::Executable {
        package: PackageName("app".into()),
        target: "app".into(),
    }
}

// @mara verifies REQ-ATTRIBUTION
// @mara verifies ADR-NEXTEST
#[test]
fn an_edit_selects_the_concurrent_test_that_ran_the_changed_item() {
    let project = program_workspace();
    let built = project.build(&["--test", "calls"]);
    let tests = [test("calls", "test_read"), test("calls", "test_rename")];
    let nextest = built.nextest(&["--test", "calls"]);
    let collection = built
        .collect(&nextest, &tests, &["--test-threads", "2"])
        .unwrap();
    assert!(collection.status.unwrap().success());

    let coverage: BTreeMap<_, _> = collection
        .tests
        .iter()
        .map(|(test, result)| {
            assert!(result.passed);
            assert_eq!(result.attempts.len(), 1);
            (test.name.as_str(), recorded(&result.attempts[0]))
        })
        .collect();
    for (name, action) in [("test_read", "read"), ("test_rename", "rename")] {
        let expected = items(&[
            (CALLS, "meet"),
            (CALLS, "start"),
            (CALLS, name),
            (MAIN, "main"),
            (MAIN, action),
            (MAIN, "shared"),
            ("engine/src/lib.rs", "in_library"),
        ]);
        assert_eq!(coverage[name].items, expected);
        assert_eq!(coverage[name].unmapped, BTreeSet::new());
        let programs = [app(), ArtifactId::Test(tests[0].binary.clone())];
        assert_eq!(coverage[name].programs, programs.into());
    }

    let selected = |old: &str, new: &str| -> Vec<&str> {
        assert_eq!(PROGRAM.matches(old).count(), 1);
        let parse = |text: &str| RustSource::parse(SourcePath::new(MAIN).unwrap(), text.as_bytes());
        let edited = parse(&PROGRAM.replace(old, new));
        let changes = SourceChanges::between(Some(&parse(PROGRAM)), Some(&edited));
        assert!(changes.uncertain.is_empty());
        coverage
            .iter()
            .filter(|(_, coverage)| !coverage.items.is_disjoint(&changes.changed))
            .map(|(name, _)| *name)
            .collect()
    };
    assert_eq!(selected("shared() + 1", "shared() + 10"), ["test_read"]);
    assert_eq!(selected("shared() + 2", "shared() + 20"), ["test_rename"]);
    assert_eq!(
        selected("engine::in_library()", "engine::in_library() + 1"),
        ["test_read", "test_rename"]
    );
    let none: [&str; 0] = [];
    assert_eq!(selected("fn read()", "// A comment.\nfn read()"), none);
}

// @mara verifies REQ-ATTRIBUTION
// @mara verifies ADR-BUILD-IDS
#[test]
fn copies_libraries_and_retries_keep_their_own_coverage() {
    let mut project = program_workspace();
    let wrapper = project.script("wrapper", "#!/bin/sh\nexec \"$@\"\n");
    for name in ["RUSTC_WRAPPER", "EXPECTED_WRAPPER"] {
        project
            .environment
            .insert(name.into(), wrapper.clone().into());
    }
    // Keep an instrumented executable that the next build replaces.
    project.write("ws/app/src/main.rs", &PROGRAM.replace("+ 1", "+ 3"));
    let outdated = project.build(&["--test", "calls"]).output;
    let program = outdated.artifacts.iter().find(|a| a.id == app()).unwrap();
    fs::copy(&program.path, project.base.join("outdated")).unwrap();
    project.write("ws/app/src/main.rs", PROGRAM);

    let built = project.build(&["--test", "calls"]);
    let names = [
        "child_then_replaced",
        "copied",
        "empty_profile",
        "environment",
        "garbled_profile",
        "library",
        "outdated_program",
        "read",
        "rename",
        "replaced",
        "retried",
        "same_binary_child_then_replaced",
        "self_exec",
    ];
    let tests = names.map(|name| test("calls", name));
    let nextest = built.nextest(&["--test", "calls"]);
    let collection = built
        .collect(&nextest, &tests, &["--retries", "1", "--no-fail-fast"])
        .unwrap();
    assert!(collection.status.unwrap().success());
    assert!(collection.tests.values().all(|result| result.passed));
    let attempts = |name: &str| &collection.tests[&test("calls", name)].attempts[..];
    let harness = ArtifactId::Test(tests[0].binary.clone());

    let [copied] = attempts("copied") else {
        panic!("one attempt")
    };
    assert!(recorded(copied).items.contains(&item(MAIN, "read")));
    assert!(!recorded(copied).items.contains(&item(MAIN, "rename")));
    assert_eq!(recorded(copied).programs, [app(), harness.clone()].into());

    // The test links the same library as the executable and never starts the executable.
    let [library] = attempts("library") else {
        panic!("one attempt")
    };
    assert_eq!(
        recorded(library).items,
        items(&[(CALLS, "library"), ("engine/src/lib.rs", "in_library")])
    );
    assert_eq!(recorded(library).programs, [harness].into());

    let [first, second] = attempts("retried") else {
        panic!("two attempts")
    };
    for (attempt, ran, other) in [(first, "read", "rename"), (second, "rename", "read")] {
        assert!(recorded(attempt).items.contains(&item(MAIN, ran)));
        assert!(!recorded(attempt).items.contains(&item(MAIN, other)));
    }

    // A macro outside every function defined the code that ran.
    let [environment] = attempts("environment") else {
        panic!("one attempt")
    };
    assert_eq!(
        recorded(environment).unmapped,
        [built.root.join(CALLS)].into()
    );

    for (name, cause) in [
        ("empty_profile", "empty profile"),
        ("garbled_profile", "could not read"),
        ("outdated_program", "outside the instrumented build"),
    ] {
        let [AttemptCoverage::Incomplete { known, reason }] = attempts(name) else {
            panic!("{:?}", attempts(name))
        };
        assert!(reason.contains(cause), "{reason}");
        assert!(known.items.contains(&item(CALLS, name)));
    }

    // Both passed. One left no profile, and the other left only its child's.
    assert_eq!(attempts("replaced"), [AttemptCoverage::Missing]);
    let [AttemptCoverage::Incomplete { known, .. }] = attempts("child_then_replaced") else {
        panic!("{:?}", attempts("child_then_replaced"))
    };
    assert_eq!(known.programs, [app()].into());
    assert!(known.items.contains(&item(MAIN, "read")));

    let replaced = "same_binary_child_then_replaced";
    let [AttemptCoverage::Incomplete { known, reason }] = attempts(replaced) else {
        panic!("{:?}", attempts(replaced))
    };
    assert!(reason.contains("test process"), "{reason}");
    assert!(known.items.contains(&item(CALLS, "helper")));
    assert!(known.items.contains(&item(MAIN, "read")));
    assert!(!known.items.contains(&item(CALLS, replaced)));

    let [AttemptCoverage::Incomplete { known, reason }] = attempts("self_exec") else {
        panic!("{:?}", attempts("self_exec"))
    };
    assert!(reason.contains("self_exec"), "{reason}");
    assert!(known.items.contains(&item(CALLS, "helper")));
    assert!(!known.items.contains(&item(CALLS, "self_exec")));

    let [AttemptCoverage::Incomplete { known, reason }] = attempts("read") else {
        panic!("{:?}", attempts("read"))
    };
    assert!(reason.contains("calls::read"), "{reason}");
    assert!(known.items.contains(&item(MAIN, "read")));
    assert!(known.items.contains(&item(CALLS, "helper")));
    assert!(!known.items.contains(&item(CALLS, "read")));

    let [rename] = attempts("rename") else {
        panic!("one attempt")
    };
    let hits = &recorded(rename).items;
    assert!(hits.contains(&item(CALLS, "rename")));
    assert!(!hits.contains(&item(MAIN, "rename")));

    let stray = fs::read_dir(built.root.join("app"))
        .unwrap()
        .any(|entry| entry.unwrap().path().extension() == Some("profraw".as_ref()));
    assert!(!stray, "a listing wrote a profile into the source tree");
}

// @mara verifies REQ-PROFILE-RECOVERY
// @mara verifies REQ-COLLECTION-RESULTS
// @mara verifies ADR-PROFILE-CHECKS
#[test]
fn an_unusable_profile_costs_only_its_own_hits() {
    let project = program_workspace();
    project.write("notes", "the user's");
    let private = ["symbolic", "hard"].map(|name| project.base.join(name));
    for path in &private {
        fs::write(path, "private").unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o0)).unwrap();
    }
    let built = project.build(&["--test", "calls"]);
    let nextest = built.nextest(&["--test", "calls"]);
    let failing = test("calls", "failing_with_truncated_child");
    let names = [
        "hard_link",
        "mixed_children",
        "only_empty",
        "only_truncated",
        "replaced",
        "replaced_directory",
        "restrictive_umask",
        "symbolic_link",
    ];
    let mut tests = names.map(|name| test("calls", name)).to_vec();
    tests.push(failing.clone());
    let collection = built
        .collect(&nextest, &tests, &["--no-fail-fast"])
        .unwrap();

    // A lost profile neither hides a failure nor causes one.
    assert_eq!(collection.status.unwrap().code(), Some(100));
    for (test, result) in &collection.tests {
        assert_eq!(result.passed, *test != failing, "{test}");
    }
    let snapshot = WorkspaceSnapshot::capture(&built.root, None).unwrap();
    let outcome = |name: &str| {
        let [attempt] = &collection.tests[&test("calls", name)].attempts[..] else {
            panic!("one attempt")
        };
        let stored = TestCoverage::of(std::slice::from_ref(attempt), &snapshot);
        (attempt, stored)
    };

    // Ripple can read the whole profile again, so nothing is lost.
    let (attempt, stored) = outcome("restrictive_umask");
    let coverage = recorded(attempt);
    assert!(coverage.items.contains(&item(MAIN, "read")));
    assert!(coverage.items.contains(&item(CALLS, "restrictive_umask")));
    assert!(coverage.programs.contains(&app()));
    assert!(matches!(stored, TestCoverage::Complete(_)), "{stored:?}");

    for (name, cause) in [
        ("mixed_children", "could not read"),
        ("failing_with_truncated_child", "could not read"),
        ("symbolic_link", "not a regular file"),
        ("hard_link", "another name"),
    ] {
        let (attempt, stored) = outcome(name);
        let AttemptCoverage::Incomplete { known, reason } = attempt else {
            panic!("{name}: {attempt:?}")
        };
        assert!(reason.contains(cause), "{name}: {reason}");
        assert!(known.items.contains(&item(CALLS, name)));
        if name.ends_with("_link") {
            continue;
        }
        // The hits of the intact child survive. Those of the truncated one do not.
        assert!(known.items.contains(&item(MAIN, "rename")));
        assert!(!known.items.contains(&item(MAIN, "read")));
        let TestCoverage::Incomplete { known, gaps } = stored else {
            panic!("{name}: {stored:?}")
        };
        assert_eq!(gaps, Gaps::new([Gap::LostHits]).unwrap());
        assert!(known.items.contains_key(&item(MAIN, "rename")));
    }
    let moved = project.base.join("moved/private.profraw");
    for path in private.iter().chain([&moved]) {
        let mode = path.metadata().unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0, "{} changed", path.display());
    }
    let notes = fs::read_to_string(project.base.join("notes")).unwrap();
    assert_eq!(notes, "the user's");

    for (name, gap) in [
        ("only_empty", Gap::UnusableProfile),
        ("only_truncated", Gap::UnusableProfile),
        ("replaced_directory", Gap::UnusableProfile),
        ("replaced", Gap::NoProfile),
    ] {
        let (attempt, stored) = outcome(name);
        let unusable = matches!(attempt, AttemptCoverage::Unusable(reason) if !reason.is_empty());
        assert_eq!(unusable, gap == Gap::UnusableProfile, "{name}: {attempt:?}");
        let gaps = Gaps::new([gap]).unwrap();
        assert_eq!(stored, TestCoverage::Missing { gaps }, "{name}");
    }

    // A test without a result is an error, unlike a test without coverage.
    let skipped = test("calls", "mixed_children");
    let plan = [failing.clone(), skipped.clone()];
    let args = ["--test-threads", "1", "--fail-fast"];
    let (stopped, _) = mismatch(built.collect(&nextest, &plan, &args));
    assert_eq!(stopped.missing, set(&[skipped]));
    assert_eq!(stopped.results, BTreeMap::from([(failing, false)]));
}

// @mara verifies REQ-COLLECTION-RESULTS
// @mara verifies REQ-PROFILE-RECOVERY
#[test]
fn an_entry_that_is_no_record_neither_stops_collection_nor_hides_lost_hits() {
    let project = program_workspace();
    let built = project.build(&["--test", "calls"]);
    let nextest = built.nextest(&["--test", "calls"]);
    let tests = ["renamed_directory", "stray_entries"].map(|name| test("calls", name));
    let collection = built.collect(&nextest, &tests, &[]).unwrap();
    assert!(collection.tests.values().all(|result| result.passed));
    let [renamed, stray] = tests
        .each_ref()
        .map(|test| &collection.tests[test].attempts);
    recorded(&stray[0]);
    let [AttemptCoverage::Incomplete { known, reason }] = &renamed[..] else {
        panic!("{renamed:?}")
    };
    assert!(reason.contains("replaced"), "{reason}");
    assert!(known.items.contains(&item(CALLS, "renamed_directory")));
}

// @mara verifies REQ-PROFILE-RECOVERY
// @mara verifies ADR-PROFILE-CHECKS
#[test]
fn a_new_directory_for_a_removed_one_leaves_the_attempt_incomplete() {
    let project = program_workspace();
    let built = project.build(&["--test", "calls"]);
    let nextest = built.nextest(&["--test", "calls"]);
    let tests = ["removed_directory", "private_session"].map(|name| test("calls", name));
    let collection = built.collect(&nextest, &tests, &[]).unwrap();
    assert!(collection.tests.values().all(|result| result.passed));
    let [removed, private] = tests
        .each_ref()
        .map(|test| &collection.tests[test].attempts);
    recorded(&private[0]);
    let [AttemptCoverage::Incomplete { known, reason }] = &removed[..] else {
        panic!("{removed:?}")
    };
    assert!(reason.contains("replaced"), "{reason}");
    assert!(known.items.contains(&item(CALLS, "removed_directory")));
    assert!(!known.items.contains(&item(MAIN, "read")));
}

// @mara verifies REQ-PROFILE-RECOVERY
// @mara verifies ADR-PROFILE-CHECKS
#[test]
fn the_name_of_a_profile_cannot_hide_its_hits() {
    let project = program_workspace();
    let built = project.build(&["--test", "calls"]);
    let nextest = built.nextest(&["--test", "calls"]);
    let names = [
        "name_bytes",
        "name_comment",
        "name_newline",
        "name_option",
        "name_spaces",
        "name_weight",
    ];
    let mut tests = names.map(|name| test("calls", name)).to_vec();
    let bare = test("calls", "name_extension_only");
    tests.push(bare.clone());
    let mut collection = built.collect(&nextest, &tests, &[]).unwrap();
    let bare = collection.tests.remove(&bare).unwrap().attempts;
    let wrong: Vec<_> = collection
        .tests
        .iter()
        .filter(|(_, result)| {
            !matches!(&result.attempts[..], [AttemptCoverage::Recorded(coverage)]
                if coverage.items.contains(&item(MAIN, "read")))
        })
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
    let [AttemptCoverage::Incomplete { reason, .. }] = &bare[..] else {
        panic!("{bare:?}")
    };
    assert!(reason.contains("empty profile"), "{reason}");
}

// @mara verifies REQ-PROFILE-RECOVERY
// @mara verifies ADR-PROFILE-CHECKS
#[test]
fn a_directory_in_the_place_of_an_attempts_keeps_its_permissions() {
    let project = program_workspace();
    project.write("other/other.profraw", "private");
    // Shows the permissions even after collection has removed the file.
    let private = fs::File::open(project.base.join("other/other.profraw")).unwrap();
    private
        .set_permissions(fs::Permissions::from_mode(0o0))
        .unwrap();
    let built = project.build(&["--test", "calls"]);
    let exchanged = test("calls", "exchanged_directory");
    let nextest = built.nextest(&["--test", "calls"]);
    let collection = built
        .collect(&nextest, std::slice::from_ref(&exchanged), &[])
        .unwrap();
    let mode = private.metadata().unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0);
    let attempts = &collection.tests[&exchanged].attempts;
    let [AttemptCoverage::Incomplete { reason, .. }] = &attempts[..] else {
        panic!("{attempts:?}")
    };
    assert!(reason.contains("replaced"), "{reason}");
}

/// Collect one test while a process that outlived it still changes its profiles.
///
/// Discovery names a toolchain whose `llvm-profdata` runs `change` once, right before its first
/// call or right after its first failure. All the work is still done by the real tools. `change`
/// starts in the attempt directory. `$pid` is the process ID of the test, `$scratch` its `SCRATCH`.
fn collect_during(name: &str, before: bool, change: &str) -> AttemptCoverage {
    let mut project = program_workspace();
    let cargo = project.environment[&OsString::from("CARGO")].clone();
    let listing = project.script(
        "cargo-list",
        r#"#!/bin/sh
if [ "$1 $2" = "nextest list" ]; then
    "$REAL_CARGO" "$@" > "$SCRATCH/listing" || exit
    tools=$(sed -n 's|.*"libdir":{[^}]*"path":"\([^"]*\)/lib"}.*|\1|p' "$SCRATCH/listing")
    [ -n "$tools" ] || exit 1
    ln -sfn "$tools" "$SCRATCH/real-tools"
    exec sed "s|\"$tools/lib\"|\"$SCRATCH/tools/lib\"|g" "$SCRATCH/listing"
fi
exec "$REAL_CARGO" "$@"
"#,
    );
    project.environment.insert("REAL_CARGO".into(), cargo);
    project.environment.insert("CARGO".into(), listing.into());
    let base = project.base.display();
    project.write(
        "change",
        &format!(
            "set -e\nscratch='{base}'\ncd \"$scratch\"/ws/target/ripple/collect-*/attempts\n\
             pid=$(sed 's/.*\"test_pid\":\\([0-9]*\\).*/\\1/' *.json)\n\
             cd */\n{change}\ntouch '{base}/changed'\n"
        ),
    );
    let once = format!("[ -e '{base}/changed' ] || sh '{base}/change' || exit 99");
    let (first, last) = if before {
        (once, String::new())
    } else {
        (String::new(), format!("[ $status -eq 0 ] || {once}"))
    };
    project.script(
        "tools/bin/llvm-profdata",
        &format!(
            "#!/bin/sh\n{first}\n'{base}/real-tools/bin/llvm-profdata' \"$@\"\nstatus=$?\n\
             {last}\nexit $status\n"
        ),
    );
    project.script(
        "tools/bin/llvm-cov",
        &format!("#!/bin/sh\nexec '{base}/real-tools/bin/llvm-cov' \"$@\"\n"),
    );
    let built = project.build(&["--test", "calls"]);
    let test = test("calls", name);
    let nextest = built.nextest(&["--test", "calls"]);
    let mut collection = built
        .collect(&nextest, std::slice::from_ref(&test), &[])
        .unwrap();
    assert!(project.base.join("changed").exists(), "nothing changed");
    let mut attempts = collection.tests.remove(&test).unwrap().attempts;
    assert_eq!(attempts.len(), 1);
    attempts.remove(0)
}

// @mara verifies REQ-PROFILE-RECOVERY
// @mara verifies ADR-PROFILE-CHECKS
#[test]
fn a_change_before_the_merge_cannot_hide_the_hits_of_a_child() {
    let missed: Vec<_> = ["ln -sf \"$(ls $pid-* | head -n 1)\"", ": >"]
        .into_iter()
        .filter(|replace| {
            let change = format!(
                "for file in *; do case $file in $pid-*) ;; *) {replace} \"$file\" ;; esac; done"
            );
            let attempt = collect_during("copied", true, &change);
            !recorded(&attempt).items.contains(&item(MAIN, "read"))
        })
        .collect();
    assert!(missed.is_empty(), "{missed:?}");
}

// @mara verifies REQ-PROFILE-RECOVERY
// @mara verifies ADR-PROFILE-CHECKS
#[test]
fn corrupt_profiles_emptied_after_the_failed_merge_stay_unusable() {
    let change = "for file in *; do : > \"$file\"; done";
    let attempt = collect_during("only_truncated", false, change);
    assert!(
        matches!(attempt, AttemptCoverage::Unusable(_)),
        "{attempt:?}"
    );
}

/// Later hits are lost, but the attempt never counts as complete.
// @mara verifies REQ-PROFILE-RECOVERY
// @mara verifies ADR-PROFILE-CHECKS
#[test]
fn a_profile_completed_after_the_failed_merge_leaves_the_attempt_incomplete() {
    let attempt = collect_during("late_child", false, "mv \"$scratch\"/late/* .");
    let AttemptCoverage::Incomplete { known, reason } = &attempt else {
        panic!("{attempt:?}")
    };
    assert!(reason.contains("could not read"), "{reason}");
    assert!(known.items.contains(&item(CALLS, "late_child")));
    assert!(!known.items.contains(&item(MAIN, "read")));
}

/// Two test binaries repeat the names `one` and `two`. Only `first` has the failing `broken`.
fn plain_workspace() -> Project {
    let project = Project::new();
    project.write("ws/Cargo.toml", &package("app", ""));
    project.write("ws/src/lib.rs", "");
    let cases = "#[test] fn one() {}\n#[test] fn two() {}\n";
    let broken = "#[test] fn broken() { panic!() }\n";
    project.write("ws/tests/first.rs", &format!("{cases}{broken}"));
    project.write("ws/tests/second.rs", cases);
    project
}

fn set(tests: &[TestId]) -> BTreeSet<TestId> {
    tests.iter().cloned().collect()
}

// @mara verifies REQ-ATTRIBUTION
#[test]
fn a_remapped_hit_stays_visible_even_if_the_destination_exists() {
    let mut project = plain_workspace();
    let source = project.base.join("ws");
    let copy = project.base.join("copy");
    let path = "tests/first.rs";
    fs::create_dir_all(copy.join("tests")).unwrap();
    fs::copy(source.join(path), copy.join(path)).unwrap();
    let remap = format!(
        "--remap-path-prefix={}={}",
        source.display(),
        copy.display()
    );
    project
        .environment
        .insert("CARGO_ENCODED_RUSTFLAGS".into(), remap.into());
    let built = project.build(&["--test", "first"]);
    let one = test("first", "one");
    let result = built
        .collect(
            &built.nextest(&["--test", "first"]),
            std::slice::from_ref(&one),
            &[],
        )
        .unwrap();
    assert!(result.tests[&one].passed);
    let hits = recorded(&result.tests[&one].attempts[0]);
    assert_eq!(hits.unresolved, [copy.join(path)].into());
    assert!(hits.unmapped.is_empty());
    assert!(hits.items.is_empty());
}

// @mara verifies REQ-EXECUTED-SET
// @mara verifies ADR-EXACT-EXECUTION
#[test]
fn a_run_that_differs_from_its_plan_names_every_difference() {
    let mut project = plain_workspace();
    // Stands in for a nextest that runs `second` when asked for `first`.
    let cargo = project.environment[&OsString::from("CARGO")].clone();
    let swapping = project.script(
        "cargo-swap",
        r#"#!/bin/sh
if [ -e "$SCRATCH/swap" ] && [ "$1 $2" = "nextest run" ]; then
    for arg; do
        shift
        case $arg in binary_id*) arg=$(printf %s "$arg" | sed s/first/second/) ;; esac
        set -- "$@" "$arg"
    done
fi
exec "$REAL_CARGO" "$@"
"#,
    );
    project.environment.insert("REAL_CARGO".into(), cargo);
    project.environment.insert("CARGO".into(), swapping.into());
    let built = project.build(&[]);
    let nextest = built.nextest(&[]);
    let [one, two, broken] = ["one", "two", "broken"].map(|name| test("first", name));
    let other = test("second", "one");

    let plan = [one.clone(), broken.clone()];
    let failed = built.collect(&nextest, &plan, &["--no-fail-fast"]).unwrap();
    assert_eq!(failed.status.unwrap().code(), Some(100));
    assert!(failed.tests[&one].passed);
    assert!(!failed.tests[&broken].passed);
    recorded(&failed.tests[&broken].attempts[0]);

    // The failure cancels the rest of the run.
    let plan = [broken.clone(), one.clone(), two.clone()];
    let args = ["--test-threads", "1", "--fail-fast"];
    let (missing, message) = mismatch(built.collect(&nextest, &plan, &args));
    assert_eq!(missing.missing, set(&[one.clone(), two]));
    assert!(missing.unexpected.is_empty());
    assert_eq!(missing.results, BTreeMap::from([(broken, false)]));
    for line in [
        "no result: app::first one",
        "no result: app::first two",
        "failed: app::first broken",
    ] {
        assert!(message.contains(line), "{message}");
    }

    let plan = [one.clone()];
    let args = ["-E", "binary_id(=app::second) & test(=one)"];
    let (extra, message) = mismatch(built.collect(&nextest, &plan, &args));
    assert!(extra.missing.is_empty());
    assert_eq!(extra.unexpected, set(std::slice::from_ref(&other)));
    assert!(
        message.contains("not planned: app::second one"),
        "{message}"
    );

    project.write("swap", "");
    let (swapped, message) = mismatch(built.collect(&nextest, &plan, &[]));
    assert!(swapped.status.success());
    assert_eq!(swapped.results.len(), plan.len());
    assert_eq!(swapped.missing, set(&plan));
    assert_eq!(swapped.unexpected, set(&[other]));
    assert!(message.contains("no result: app::first one"), "{message}");
    assert!(
        message.contains("not planned: app::second one"),
        "{message}"
    );
}

// @mara verifies REQ-COLLECTION-RESULTS
// @mara verifies ADR-RUN-EVIDENCE
#[test]
fn conflicting_runners_and_bypassing_wrappers_stop_collection() {
    let project = plain_workspace();
    let built = project.build(&[]);
    let one = test("first", "one");
    let plan = std::slice::from_ref(&one);
    let secret = "env TOKEN=do-not-print";

    let conflict = |nextest: &Nextest| match built.collect(nextest, plan, &[]) {
        Err(error @ CollectError::RunnerConflict(_)) => error.to_string(),
        other => panic!("{other:?}"),
    };
    let host = built.nextest(&[]);
    let triple = format!("{}-unknown-linux-gnu", std::env::consts::ARCH);
    let variable = format!(
        "CARGO_TARGET_{}_RUNNER",
        triple.to_uppercase().replace('-', "_")
    );
    let mut with_variable = host.clone();
    with_variable
        .environment
        .insert(variable.clone().into(), Some(secret.into()));
    let message = conflict(&with_variable);
    assert!(message.contains(&variable), "{message}");
    assert!(!message.contains("TOKEN"), "{message}");

    let argument = format!("target.{triple}.runner=\"{secret}\"");
    let message = conflict(&built.nextest(&["--config", &argument]));
    assert!(message.contains(&triple), "{message}");
    assert!(!message.contains("TOKEN"), "{message}");

    let file = |condition: &str| {
        let setting = format!("[target.'cfg({condition})']\nrunner = \"{secret}\"\n");
        project.write("ws/.cargo/config.toml", &setting);
    };
    file("unix");
    let message = conflict(&host);
    assert!(message.contains("cfg(unix)"), "{message}");
    assert!(!message.contains("TOKEN"), "{message}");
    // Nextest evaluates platform flags independently of rustc's debug profile.
    let runner = project.script(
        "runner",
        "#!/bin/sh\nif [ -n \"$NEXTEST_TEST_NAME\" ]; then : > \"$SCRATCH/ran\"; fi\nexec \"$@\"\n",
    );
    project.write(
        "ws/.cargo/config.toml",
        &format!("[target.'cfg(not(debug_assertions))']\nrunner = [{runner:?}]\n"),
    );
    let suite = host.discover().unwrap();
    let ran = project.base.join("ran");
    assert!(!ran.exists());
    assert!(suite.plan(plan).run_command().status().unwrap().success());
    assert!(ran.exists(), "ordinary nextest must use the runner");
    let message = conflict(&host);
    assert!(message.contains("cfg(not(debug_assertions))"), "{message}");

    // A runner for another platform is no conflict.
    file("windows");
    built.collect(&host, plan, &[]).unwrap();

    project.script("wrap", "#!/bin/sh\nexec \"$@\"\n");
    let wrapper = |target_runner: &str| {
        let script = project.base.join("wrap");
        project.write(
            "ws/.config/nextest.toml",
            &format!(
                "experimental = [\"wrapper-scripts\"]\n\
                 [scripts.wrapper.plain]\ncommand = {{ command-line = [{script:?}] }}\n\
                 target-runner = \"{target_runner}\"\n\
                 [[profile.default.scripts]]\nfilter = \"test(=one)\"\nrun-wrapper = \"plain\"\n"
            ),
        );
    };
    wrapper("ignore");
    let plan = [one.clone(), test("first", "two")];
    let (bypassed, message) = mismatch(built.collect(&host, &plan, &[]));
    assert!(bypassed.status.success());
    assert!(bypassed.missing.is_empty() && bypassed.unexpected.is_empty());
    let attempt = AttemptId {
        test: one,
        number: 1,
    };
    assert_eq!(bypassed.bypassed, [attempt].into());
    assert!(
        message.contains("bypassed collection: app::first one"),
        "{message}"
    );
    assert!(message.contains("wrapper script"), "{message}");
    for position in ["within-wrapper", "around-wrapper"] {
        wrapper(position);
        built.collect(&host, &plan, &[]).unwrap();
    }
}

// @mara verifies REQ-COLLECTION-RESULTS
// @mara verifies ADR-RUN-EVIDENCE
#[test]
fn results_come_only_from_the_report_of_this_run() {
    let project = plain_workspace();
    let built = project.build(&[]);
    let plan = [test("first", "one"), test("second", "one")];
    // Nextest stops before it runs a test.
    let invalid = ["--test-threads", "none"];
    let no_report = |nextest: &Nextest| match built.collect(nextest, &plan, &invalid) {
        Err(CollectError::NoReport { status, path }) => {
            assert!(!status.success());
            path
        }
        other => panic!("{other:?}"),
    };
    no_report(&built.nextest(&[]));

    let foreign = BuildOutput::default();
    let nextest = built.nextest(&[]);
    let suite = nextest.discover().unwrap();
    let result = collect(
        &built.config,
        &foreign,
        &built.root,
        &suite.plan(&plan),
        &[],
    );
    let Err(CollectError::OtherBuild(binaries)) = result else {
        panic!("{result:?}")
    };
    assert_eq!(
        binaries,
        plan.each_ref().map(|test| test.binary.clone()).into()
    );
    let empty = collect(&built.config, &foreign, &built.root, &suite.plan([]), &[]).unwrap();
    assert!(empty.status.is_none() && empty.tests.is_empty());

    // `child` inherits its report through `parent`. A setup script adds a suite to it.
    project.write(
        "ws/.config/nextest.toml",
        "experimental = [\"setup-scripts\"]\n\
         [scripts.setup.prepare]\ncommand = \"true\"\n\
         [store]\ndir = \"kept\"\n\
         [profile.parent.junit]\npath = \"mine.xml\"\nreport-skipped = \"all\"\n\
         [profile.child]\ninherits = \"parent\"\ndefault-filter = \"not test(=two)\"\n\
         [[profile.child.scripts]]\nfilter = \"all()\"\nsetup = \"prepare\"\n",
    );
    let mut by_environment = built.nextest(&[]);
    by_environment
        .environment
        .insert("NEXTEST_PROFILE".into(), Some("child".into()));
    for nextest in [
        built.nextest(&["-P", "child"]),
        by_environment,
        built.nextest(&["-vPchild"]),
    ] {
        let report = built.root.join("kept/child/mine.xml");
        built.collect(&nextest, &plan, &[]).unwrap();
        let written = fs::read(&report).unwrap();
        assert!(String::from_utf8_lossy(&written).contains("@setup-script:prepare"));
        // The report of the earlier run names the same tests.
        assert_eq!(no_report(&nextest), report);
        assert_eq!(fs::read(&report).unwrap(), written);
        built.collect(&nextest, &plan, &[]).unwrap();
        assert_ne!(fs::read(&report).unwrap(), written);
    }
}
