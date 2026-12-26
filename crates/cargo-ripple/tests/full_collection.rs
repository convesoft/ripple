//! Runs `cargo ripple collect --full` on disposable workspaces with the real Cargo, nextest and
//! LLVM tools. The variable `MODE` tells the tests of the fixture how to disturb the collection.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, ErrorKind, Write as _};
use std::os::fd::OwnedFd;
use std::os::unix::fs::{PermissionsExt as _, symlink};
use std::os::unix::net::UnixStream;
use std::os::unix::process::ExitStatusExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::time::{Duration, Instant};

use cargo_ripple::PackageName;
use cargo_ripple::baseline::store::{DEFAULT_PATH, load};
use cargo_ripple::baseline::{Gap, InputName, Revision, TestCoverage, Value};
use cargo_ripple::build::ArtifactId;
use cargo_ripple::nextest::{TestBinaryId, TestId};
use rustix::fs::{Mode, OFlags};
use rustix::process::{Pid, Signal, kill_process};
use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
use rustix::termios::{LocalModes, OptionalActions, tcgetattr, tcsetattr};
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
use std::sync::atomic::{AtomicUsize, Ordering};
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

static INTERRUPTS: AtomicUsize = AtomicUsize::new(0);

extern "C" fn count(_: i32) {
    INTERRUPTS.fetch_add(1, Ordering::SeqCst);
}

unsafe extern "C" {
    fn signal(number: i32, handler: extern "C" fn(i32)) -> usize;
}

/// Name this process in a file that appears in one step.
fn announce(name: &str) {
    std::fs::write(scratch("staged"), std::process::id().to_string()).unwrap();
    std::fs::rename(scratch("staged"), scratch(name)).unwrap();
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
        "" | "prompt" | "report" => {}
        "corrupt" => std::fs::write(profile.with_file_name("added.profraw"), "garbled").unwrap(),
        "lost" | "no coverage" => vanish(),
        "failure" => panic!("the test fails"),
        "no record" => {
            std::fs::remove_file(profile.parent().unwrap().with_extension("json")).unwrap();
        }
        "nextest dies" => {
            announce("blocked");
            kill("-KILL", parent_id());
            // A signal leaves LLVM no chance to write a profile.
            kill("-KILL", std::process::id());
        }
        "commit" => {
            let identity = ["-c", "user.name=Test", "-c", "user.email=test@example.com"];
            let commit = ["commit", "-q", "--allow-empty", "-m", "moved"];
            assert!(Command::new("git").args(identity).args(commit).status().unwrap().success());
        }
        "edit" => std::fs::write("notes.txt", "changed").unwrap(),
        "link" => {
            std::fs::remove_file("notes.txt").unwrap();
            std::os::unix::fs::symlink("coverage.sqlite.lock", "notes.txt").unwrap();
        }
        "replace" => std::fs::rename(scratch("other.sqlite"), baseline).unwrap(),
        "remove" => std::fs::remove_file(baseline).unwrap(),
        "blocked test" => {
            announce("blocked");
            std::thread::sleep(Duration::from_secs(20));
            announce("survived");
        }
        "counted test" => {
            // No shell here. Bash loses a SIGINT that arrives just after a command has ended.
            const SIGINT: i32 = 2;
            // SAFETY: The handler only changes an atomic number.
            unsafe { signal(SIGINT, count) };
            announce("blocked");
            for _ in 0..2000 {
                if INTERRUPTS.load(Ordering::SeqCst) > 0 {
                    // Nextest kills it during the pause if it gets the signal twice.
                    std::fs::write(scratch("signals"), "INT\n").unwrap();
                    std::thread::sleep(Duration::from_secs(1));
                    let signals = "INT\n".repeat(INTERRUPTS.load(Ordering::SeqCst));
                    std::fs::write(scratch("signals"), signals + "ended\n").unwrap();
                    panic!("interrupted");
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            announce("survived");
        }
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

/// Disturbs a build. In one mode, only a child that ignores the signals is left to stop.
/// The child that blocks is no shell, since Bash can lose a SIGINT while it runs commands.
const BUILD_SCRIPT: &str = r##"use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo::rerun-if-env-changed=MODE");
    let script = match &*std::env::var("MODE").unwrap() {
        "blocked build" => "exec \"$0\"",
        "stubborn build" => "trap '' INT TERM; exec \"$0\"",
        "child" => {
            let scratch = PathBuf::from(std::env::var_os("SCRATCH").unwrap());
            std::fs::write(scratch.join("staged"), std::process::id().to_string()).unwrap();
            std::fs::rename(scratch.join("staged"), scratch.join("blocked")).unwrap();
            std::thread::sleep(std::time::Duration::from_secs(20));
            std::fs::write(scratch.join("survived"), "").unwrap();
            return;
        }
        "prompt" => {
            let announce =
                "echo $$ > \"$SCRATCH/staged\"; mv \"$SCRATCH/staged\" \"$SCRATCH/blocked\"";
            let read = "read -r answer < /dev/tty; echo \"$answer\" > \"$SCRATCH/answer\"";
            let script = format!("{announce}; {read}");
            assert!(Command::new("sh").args(["-c", &script]).status().unwrap().success());
            return;
        }
        "report" => {
            // The program starts in the directory of the package.
            std::fs::create_dir_all(".config").unwrap();
            let config = "[profile.default.junit]\npath = \"../../../../store/baseline.sqlite\"\n";
            std::fs::write(".config/nextest.toml", config).unwrap();
            return;
        }
        "store" => {
            std::fs::create_dir_all(".config").unwrap();
            let config = "[store]\ndir = \"../store/baseline.sqlite-wal\"\n\
                          [profile.default.junit]\npath = \"../../../junit.xml\"\n";
            std::fs::write(".config/nextest.toml", config).unwrap();
            return;
        }
        _ => return,
    };
    let program = std::env::current_exe().unwrap();
    let mut child = Command::new("sh");
    child.args(["-c", script]).arg(program).env("MODE", "child");
    child.status().unwrap();
}
"##;

/// A test harness that can block while nextest lists its tests. It has none.
const HARNESS: &str = r##"fn main() {
    if std::env::var("MODE").unwrap() == "blocked listing" {
        let scratch = std::path::PathBuf::from(std::env::var_os("SCRATCH").unwrap());
        // Nextest starts two of these at once.
        let staged = scratch.join(std::process::id().to_string());
        std::fs::write(&staged, std::process::id().to_string()).unwrap();
        std::fs::rename(staged, scratch.join("blocked")).unwrap();
        std::thread::sleep(std::time::Duration::from_secs(20));
        std::fs::write(scratch.join("survived"), "").unwrap();
    }
}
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

    fn command(&self, root: &Path, args: &[&str]) -> Command {
        let mut command = Command::new(RIPPLE);
        command
            .args(args)
            .current_dir(root)
            .env_clear()
            .envs(&self.environment);
        command
    }

    fn run(&self, root: &Path, args: &[&str]) -> Output {
        self.command(root, args).output().unwrap()
    }

    fn collect_with(&self, args: &[&str]) -> (Json, Output) {
        let args = [&["ripple", "collect", "--full", "--json"], args].concat();
        let output = self.run(&self.root(), &args);
        (self.report(&output), output)
    }

    fn report(&self, output: &Output) -> Json {
        let report: Json = serde_json::from_slice(&output.stdout)
            .unwrap_or_else(|error| panic!("{error}: {output:?}"));
        assert_eq!(report["report"], "collect");
        assert_eq!(report["version"], 1);
        self.assert_no_private_files();
        report
    }

    /// Whatever happened, nothing private stays behind.
    fn assert_no_private_files(&self) {
        let private = fs::read_dir(self.root().join("target/ripple"));
        for entry in private.into_iter().flatten() {
            let name = entry.unwrap().file_name();
            assert!(!name.to_string_lossy().starts_with("collect-"), "{name:?}");
        }
    }

    /// Collect into a directory of its own outside the workspace.
    fn collect(&self) -> (Json, Output) {
        self.collect_suite(&[])
    }

    fn collect_suite(&self, suite: &[&str]) -> (Json, Output) {
        self.collect_with(&[&["--baseline", "../store/baseline.sqlite", "--"], suite].concat())
    }

    /// Start a collection and wait until a process of the fixture blocks it. Returns the ID of
    /// that process.
    fn blocked(&mut self, mode: &str) -> (Child, u32) {
        self.set("MODE", mode);
        // A second listing can have named itself after the first one was taken.
        let _ = fs::remove_file(self.base.join("blocked"));
        let ripple = self
            .command(&self.root(), &COLLECT)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        (ripple, self.blocking_process())
    }

    /// Wait until a process of the fixture names itself, and take the name.
    fn blocking_process(&self) -> u32 {
        self.take_number("blocked")
    }

    fn take_number(&self, name: &str) -> u32 {
        let file = self.base.join(name);
        wait_until(name, || file.exists());
        let number = fs::read_to_string(&file).unwrap();
        fs::remove_file(file).unwrap();
        number.trim().parse().unwrap()
    }

    /// The test got one SIGINT and had the time to end by itself.
    fn assert_one_interrupt(&self) {
        let signals = self.base.join("signals");
        assert_eq!(fs::read_to_string(&signals).unwrap(), "INT\nended\n");
        fs::remove_file(signals).unwrap();
    }

    /// Start a collection in the foreground of a new terminal.
    fn on_terminal(&mut self, mode: &str, stops_background_output: bool) -> Terminal {
        self.set("MODE", mode);
        let flags = OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC;
        let keyboard = openpt(flags).unwrap();
        grantpt(&keyboard).unwrap();
        unlockpt(&keyboard).unwrap();
        let name = ptsname(&keyboard, Vec::new()).unwrap();
        let flags = OFlags::RDWR | OFlags::NOCTTY | OFlags::CLOEXEC;
        let screen = File::from(rustix::fs::open(name, flags, Mode::empty()).unwrap());
        if stops_background_output {
            let mut settings = tcgetattr(&screen).unwrap();
            settings.local_modes |= LocalModes::TOSTOP;
            tcsetattr(&screen, OptionalActions::Now, &settings).unwrap();
        }
        // The shell outlives Ripple. Otherwise the end of the session would end what Ripple left.
        let script = r#"
            trap : INT
            sh -c 'echo $$ > "$SCRATCH/number"; mv "$SCRATCH/number" "$SCRATCH/ripple"
                   exec "$@"' sh "$@" > "$SCRATCH/result"
            echo $? > "$SCRATCH/number"; mv "$SCRATCH/number" "$SCRATCH/status"
            read -r _"#;
        let shell = Command::new("setsid")
            .args(["--ctty", "sh", "-c", script, "sh", RIPPLE])
            .args(COLLECT)
            .current_dir(self.root())
            .env_clear()
            .envs(&self.environment)
            .stdin(screen.try_clone().unwrap())
            .stdout(screen.try_clone().unwrap())
            .stderr(screen)
            .spawn()
            .unwrap();
        let keyboard = File::from(keyboard);
        let mut output = keyboard.try_clone().unwrap();
        let mut log = File::create(self.base.join("screen")).unwrap();
        // Ends with an error once no process has the terminal open.
        std::thread::spawn(move || io::copy(&mut output, &mut log));
        Terminal {
            shell,
            keyboard,
            ripple: self.take_number("ripple"),
        }
    }

    /// Wait until the collection on a terminal ends. The terminal stays open.
    fn result(&self) -> (Json, Output) {
        let status = i32::try_from(self.take_number("status")).unwrap();
        let output = Output {
            status: ExitStatus::from_raw(status << 8),
            stdout: fs::read(self.base.join("result")).unwrap(),
            stderr: fs::read(self.base.join("screen")).unwrap(),
        };
        (self.report(&output), output)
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
        self.refused_suite(&[], cause)
    }

    fn refused_suite(&self, suite: &[&str], cause: &str) -> Json {
        let stopped = |previous| {
            let (report, output) = self.collect_suite(suite);
            assert_stopped(&report, &output, cause, previous);
            report
        };
        let aside = self.base.join("aside");
        fs::rename(self.store(), &aside).unwrap();
        stopped("absent");
        assert!(!self.store().exists());
        fs::rename(aside, self.store()).unwrap();

        let before = listing(&self.store());
        assert!(!before.is_empty());
        let report = stopped("intact");
        assert_eq!(before, listing(&self.store()));
        report
    }

    fn stopped(&self, cause: &str, previous: &str) -> Json {
        let (report, output) = self.collect();
        assert_stopped(&report, &output, cause, previous);
        report
    }
}

const COLLECT: [&str; 5] = [
    "collect",
    "--full",
    "--json",
    "--baseline",
    "../store/baseline.sqlite",
];

/// A pseudo-terminal with a session of its own.
struct Terminal {
    shell: Child,
    keyboard: File,
    ripple: u32,
}

impl Terminal {
    fn press(&mut self, keys: &str) {
        self.keyboard.write_all(keys.as_bytes()).unwrap();
    }
}

/// The kernel then hangs up on every process that still uses the terminal.
impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = self.shell.kill();
        let _ = self.shell.wait();
    }
}

/// The outcome, the exit status, and the cause must agree with the contract. Every list is there.
fn assert_stopped(report: &Json, output: &Output, cause: &str, previous: &str) {
    let (outcome, status) = match cause {
        "tests-failed" => ("tests-failed", 3),
        "dirty-checkout"
        | "missing-results"
        | "changed-inputs"
        | "no-tests"
        | "conflicting-report"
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
    let lists = [
        ("paths", &["dirty-checkout", "changed-inputs"][..]),
        ("inputs", &["changed-inputs"]),
        ("failed", &["tests-failed"]),
        ("missing", &["missing-results"]),
        ("unexpected", &["missing-results"]),
        ("unaccounted", &["missing-results"]),
    ];
    for (list, causes) in lists {
        let list = report[list].as_array().unwrap();
        assert!(list.is_empty() || causes.contains(&cause), "{report}");
    }
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    while !done() {
        assert!(Instant::now() < end, "{what}: not within a minute");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Whether a process still runs. One that only waits for its parent does not.
fn runs(pid: u32) -> bool {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat"));
    stat.is_ok_and(|stat| {
        let (_, state) = stat.rsplit_once(") ").unwrap();
        !state.starts_with(['Z', 'X'])
    })
}

fn signal(ripple: &Child, signal: Signal) {
    kill_process(Pid::from_child(ripple), signal).unwrap();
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

    // Nextest stops before it runs a test.
    project.set("MODE", "");
    let report = project.refused_suite(&["--test-threads", "none"], "run-failed");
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

/// No ignore rule covers the baseline, and Git tracks it after the first collection.
// @mara verifies REQ-FULL-COLLECTION
// @mara verifies REQ-WORKSPACE-CHANGES
// @mara verifies ADR-COLLECTION-INPUTS
#[test]
fn a_baseline_inside_the_checkout_does_not_make_it_dirty() {
    let project = checkout();
    let root = project.root();
    let collect = || project.collect_with(&["--baseline", "coverage.sqlite"]).0;
    assert_eq!(collect()["result"], "new-coverage");
    git(&root, &["add", "Cargo.lock"]);
    git(&root, &["commit", "-qm", "lockfile"]);
    let untracked = collect();
    assert_eq!(untracked["result"], "unchanged-coverage", "{untracked}");
    commit(&root);
    // Each of these replaces a tracked file, and the second starts with that difference.
    for _ in 0..2 {
        let tracked = collect();
        assert_eq!(tracked["result"], "unchanged-coverage", "{tracked}");
    }
    assert!(!git(&root, &["status", "--porcelain"]).is_empty());
    let baseline = load(&root.join("coverage.sqlite")).unwrap().unwrap();
    assert!(!baseline.inputs.keys().any(|path| {
        let path = path.as_path().to_str().unwrap();
        path.contains("coverage.sqlite")
    }));
}

/// Restoring only the baseline leaves `target` without a cache mark, and no ignore rule covers it.
// @mara verifies REQ-FULL-COLLECTION
// @mara verifies ADR-COLLECTION-INPUTS
#[test]
fn build_outputs_without_a_cache_mark_are_no_inputs() {
    for in_git in [true, false] {
        let project = workspace();
        let root = project.root();
        if in_git {
            git(&root, &["init", "-q"]);
            commit(&root);
        }
        let collect = || {
            let (report, _) = project.collect_with(&["--baseline", DEFAULT_PATH]);
            report["result"].clone()
        };
        assert_eq!(collect(), "new-coverage");
        if in_git {
            // Not the build outputs, since a tracked file is an input wherever it lies.
            git(&root, &["add", "Cargo.lock"]);
            git(&root, &["commit", "-qm", "lockfile"]);
        }
        let baseline = root.join(DEFAULT_PATH);
        let content = fs::read(&baseline).unwrap();
        fs::remove_dir_all(root.join("target")).unwrap();
        fs::create_dir_all(baseline.parent().unwrap()).unwrap();
        fs::write(&baseline, content).unwrap();
        for _ in 0..2 {
            assert_eq!(collect(), "unchanged-coverage", "in Git: {in_git}");
        }
        assert!(!root.join("target/CACHEDIR.TAG").exists());
        let stored = load(&baseline).unwrap().unwrap();
        let mut paths = stored.inputs.keys().map(|path| path.as_path());
        assert!(!paths.any(|path| path.starts_with("target")));
    }
}

/// The compiler reads this file, but the build writes it, so it is no input.
// @mara verifies REQ-FULL-COLLECTION
// @mara verifies REQ-WORKSPACE-CHANGES
// @mara verifies ADR-COLLECTION-INPUTS
#[test]
fn a_file_that_a_build_script_writes_into_the_target_directory_is_no_input() {
    for in_git in [true, false] {
        let project = workspace();
        let root = project.root();
        project.write(
            "ws/build.rs",
            "fn main() {
                 println!(\"cargo::rerun-if-changed=build.rs\");
                 let code = \"pub fn shared() -> u32 { 1 }\";
                 std::fs::write(\"target/generated.rs\", code).unwrap();
             }",
        );
        project.write("ws/src/lib.rs", "include!(\"../target/generated.rs\");\n");
        // Neither a cache mark nor an ignore rule covers the directory.
        fs::create_dir(root.join("target")).unwrap();
        if in_git {
            git(&root, &["init", "-q"]);
            commit(&root);
        }
        let collect = || project.collect_with(&["--baseline", DEFAULT_PATH]).0;
        let first = collect();
        assert_eq!(first["result"], "new-coverage", "in Git: {in_git}, {first}");
        if in_git {
            git(&root, &["add", "Cargo.lock"]);
            git(&root, &["commit", "-qm", "lockfile"]);
        }
        // Now the file exists before the build.
        let second = collect();
        let result = &second["result"];
        assert_eq!(result, "unchanged-coverage", "in Git: {in_git}, {second}");
        assert!(root.join("target/generated.rs").exists());
        assert!(!root.join("target/CACHEDIR.TAG").exists());
        let stored = load(&root.join(DEFAULT_PATH)).unwrap().unwrap();
        let mut paths = stored.inputs.keys().map(|path| path.as_path());
        assert!(!paths.any(|path| path.starts_with("target")));
    }
}

/// The names of the baseline neither hide a file that one of them links to nor one with a longer
/// name.
// @mara verifies REQ-FULL-COLLECTION
// @mara verifies ADR-COLLECTION-INPUTS
#[test]
fn a_file_beside_the_baseline_still_makes_a_checkout_dirty() {
    let project = checkout();
    let root = project.root();
    let collect = || project.collect_with(&["--baseline", "coverage.sqlite"]);
    let similar = ".coverage.sqlite.partial-settings.txt";
    project.write(
        "ws/src/lib.rs",
        "pub fn shared() -> u32 { include_str!(\"../settings.txt\").len() as u32 }\n",
    );
    project.write("ws/settings.txt", "1");
    project.write(&format!("ws/{similar}"), "1");
    symlink("settings.txt", root.join("coverage.sqlite-shm")).unwrap();
    commit(&root);
    assert_eq!(collect().0["result"], "new-coverage");
    let baseline = load(&root.join("coverage.sqlite")).unwrap().unwrap();
    let inputs = baseline.inputs.keys().map(|path| path.as_path());
    let inputs: BTreeSet<_> = inputs.collect();
    commit(&root);
    for name in ["settings.txt", similar] {
        assert!(inputs.contains(Path::new(name)), "{name}");
        project.write(&format!("ws/{name}"), "2");
        let (report, output) = collect();
        assert_stopped(&report, &output, "dirty-checkout", "intact");
        assert_eq!(report["paths"], json!([name]));
        project.write(&format!("ws/{name}"), "1");
    }
}

// @mara verifies REQ-WORKSPACE-CHANGES
// @mara verifies ADR-COLLECTION-INPUTS
#[test]
fn an_input_that_becomes_a_link_to_a_baseline_file_is_a_change() {
    let mut project = checkout();
    project.set("MODE", "link");
    let (report, output) = project.collect_with(&["--baseline", "coverage.sqlite"]);
    assert_stopped(&report, &output, "changed-inputs", "absent");
    assert_eq!(report["paths"], json!(["notes.txt"]));
    assert!(!project.root().join("coverage.sqlite").exists());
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

/// The signal goes to Ripple alone, as `kill` sends it.
// @mara verifies REQ-PUBLISH-BASELINE
// @mara verifies ADR-INTERRUPTION
#[test]
fn an_interrupted_collection_stops_every_tool_and_cleans_up() {
    interrupt_every_tool("intact");
}

// @mara verifies REQ-PUBLISH-BASELINE
// @mara verifies ADR-INTERRUPTION
#[test]
fn an_interrupted_first_collection_stops_every_tool_and_stores_nothing() {
    interrupt_every_tool("absent");
}

fn interrupt_every_tool(previous: &str) {
    let mut project = workspace();
    project.write("ws/build.rs", BUILD_SCRIPT);
    project.write("ws/tests/harness.rs", HARNESS);
    let harness = "\n[[test]]\nname = \"harness\"\nharness = false\n";
    project.write("ws/Cargo.toml", &format!("{MANIFEST}{harness}"));
    project.set("MODE", "");
    if previous == "intact" {
        project.collected();
    }
    // Empty if there is no directory.
    let before = listing(&project.store());
    for (mode, name, number) in [
        ("blocked build", "SIGINT", Signal::INT),
        ("stubborn build", "SIGTERM", Signal::TERM),
        ("blocked listing", "SIGINT", Signal::INT),
        ("blocked listing", "SIGTERM", Signal::TERM),
        ("blocked test", "SIGINT", Signal::INT),
        ("blocked test", "SIGTERM", Signal::TERM),
        ("counted test", "SIGINT", Signal::INT),
    ] {
        let (ripple, pid) = project.blocked(mode);
        signal(&ripple, number);
        let output = ripple.wait_with_output().unwrap();
        assert!(!runs(pid), "{mode}: {name} left the process behind");
        let survived = project.base.join("survived");
        assert!(
            !survived.exists(),
            "{mode}: {name} did not stop the process"
        );
        let report = project.report(&output);
        assert_stopped(&report, &output, "interrupted", previous);
        assert_failure(&report, name, "Collect again");
        if mode == "counted test" {
            project.assert_one_interrupt();
        }
        assert_eq!(before, listing(&project.store()));
        assert_eq!(project.store().exists(), previous == "intact");
    }
    project.set("MODE", "");
    let result = match previous {
        "intact" => "unchanged-coverage",
        _ => "new-coverage",
    };
    assert_eq!(project.collected()["result"], result);
}

/// With this setting, the terminal stops a background job that writes to it.
// @mara verifies REQ-FULL-COLLECTION
// @mara verifies ADR-INTERRUPTION
#[test]
fn the_tools_can_write_to_a_terminal_that_stops_background_output() {
    let mut project = workspace();
    let _terminal = project.on_terminal("", true);
    let (report, output) = project.result();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(report["result"], "new-coverage");
    let screen = String::from_utf8_lossy(&output.stderr);
    assert!(screen.contains("Compiling"), "{screen}");
}

// @mara verifies REQ-FULL-COLLECTION
// @mara verifies ADR-INTERRUPTION
#[test]
fn a_build_script_can_ask_on_the_terminal() {
    let mut project = workspace();
    project.write("ws/build.rs", BUILD_SCRIPT);
    let mut terminal = project.on_terminal("prompt", false);
    project.blocking_process();
    terminal.press("the answer\n");
    let (report, output) = project.result();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(report["result"], "new-coverage");
    let answer = fs::read_to_string(project.base.join("answer")).unwrap();
    assert_eq!(answer, "the answer\n");
}

/// Ctrl-C reaches the tools without Ripple. A signal to Ripple alone does not.
// @mara verifies REQ-PUBLISH-BASELINE
// @mara verifies ADR-INTERRUPTION
#[test]
fn an_interruption_in_a_terminal_stops_every_tool_once() {
    let mut project = workspace();
    project.write("ws/build.rs", BUILD_SCRIPT);
    project.set("MODE", "");
    project.collected();
    let before = listing(&project.store());
    for (mode, from_terminal) in [
        ("blocked build", true),
        ("blocked test", true),
        ("counted test", true),
        ("counted test", false),
    ] {
        let mut terminal = project.on_terminal(mode, false);
        let pid = project.blocking_process();
        match from_terminal {
            true => terminal.press("\u{3}"),
            false => {
                let ripple = Pid::from_raw(terminal.ripple.try_into().unwrap()).unwrap();
                kill_process(ripple, Signal::INT).unwrap();
            }
        }
        let (report, output) = project.result();
        // Ripple waits for Cargo, but not for its build script.
        wait_until("the process ends", || !runs(pid));
        assert!(!project.base.join("survived").exists(), "{mode}: too late");
        assert_stopped(&report, &output, "interrupted", "intact");
        assert_failure(&report, "SIGINT", "Collect again");
        assert_eq!(before, listing(&project.store()));
        if mode == "counted test" {
            project.assert_one_interrupt();
        }
    }
}

// @mara verifies REQ-PUBLISH-BASELINE
// @mara verifies ADR-INTERRUPTION
#[test]
fn an_interruption_cancels_a_collection_that_waits_for_another_writer() {
    let mut project = workspace();
    project.collected();
    let before = listing(&project.store());
    // A new gap would change the baseline.
    project.set("MODE", "lost");
    let path = project.store().join("baseline.sqlite.lock");
    let lock = File::open(&path).unwrap();
    lock.lock().unwrap();
    let mut command = project.command(&project.root(), &COLLECT);
    let ripple = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let files = format!("/proc/{}/fd", ripple.id());
    wait_until("the collection opens the lock file", || {
        let files = fs::read_dir(&files).unwrap().flatten();
        files
            .filter_map(|file| fs::read_link(file.path()).ok())
            .any(|file| file == path)
    });
    signal(&ripple, Signal::TERM);
    lock.unlock().unwrap();
    let output = ripple.wait_with_output().unwrap();
    let report = project.report(&output);
    assert_stopped(&report, &output, "interrupted", "intact");
    assert_eq!(before, listing(&project.store()));
}

/// The collection fails at once, and nobody reads its result.
// @mara verifies ADR-INTERRUPTION
#[test]
fn a_signal_ends_ripple_again_after_the_collection() {
    let mut project = Project::new();
    project.write(
        "bin/cargo",
        "#!/bin/sh\ntouch \"$SCRATCH/started\"\nexit 1\n",
    );
    let cargo = project.base.join("bin/cargo");
    fs::set_permissions(&cargo, fs::Permissions::from_mode(0o755)).unwrap();
    project.set("CARGO", cargo.to_str().unwrap());
    let (_reader, mut writer) = UnixStream::pair().unwrap();
    writer.set_nonblocking(true).unwrap();
    let full = loop {
        if let Err(error) = writer.write(&[0; 1 << 10]) {
            break error;
        }
    };
    assert_eq!(full.kind(), ErrorKind::WouldBlock);
    writer.set_nonblocking(false).unwrap();
    let mut command = project.command(&project.base, &["collect", "--full", "--json"]);
    let command = command.stdout(OwnedFd::from(writer)).stderr(Stdio::null());
    let mut ripple = command.spawn().unwrap();
    let started = project.base.join("started");
    wait_until("the collection starts", || started.exists());
    // Ripple ignores a signal that comes before the collection has ended.
    wait_until("the signal ends Ripple", || {
        signal(&ripple, Signal::TERM);
        ripple.try_wait().unwrap().is_some()
    });
}

/// The test ends as well, since one that outlives nextest can write there later.
// @mara verifies REQ-PUBLISH-BASELINE
#[test]
fn a_killed_nextest_leaves_the_previous_baseline_untouched() {
    let mut project = workspace();
    project.collected();
    let before = listing(&project.store());
    project.set("MODE", "nextest dies");
    let args = ["--baseline", "../store/baseline.sqlite", "--", "disturbed"];
    let args = [&["collect", "--full", "--json"], &args[..]].concat();
    let output = project.run(&project.root(), &args);
    let pid = fs::read_to_string(project.base.join("blocked")).unwrap();
    let pid = pid.parse().unwrap();
    wait_until("the test ends", || !runs(pid));
    let report = project.report(&output);
    assert_stopped(&report, &output, "run-failed", "intact");
    assert_failure(&report, "reported no test results", "collect again");
    assert_eq!(before, listing(&project.store()));
}

// @mara verifies REQ-PUBLISH-BASELINE
// @mara verifies REQ-FULL-COLLECTION
// @mara verifies ADR-COLLECT-REPORT
#[test]
fn a_suite_without_tests_never_replaces_a_baseline() {
    let project = workspace();
    project.collected();
    for suite in [
        &["typo_filter"][..],
        &["--no-tests=pass", "-E", "none()"],
        &["--no-tests=fail", "typo_filter"],
    ] {
        let report = project.refused_suite(suite, "no-tests");
        assert_failure(&report, "no test to run", "Correct the filters");
    }
}

// @mara verifies REQ-PUBLISH-BASELINE
// @mara verifies ADR-COLLECT-REPORT
#[test]
fn nextest_never_writes_its_report_over_the_baseline() {
    let project = workspace();
    project.collected();
    symlink(project.store(), project.base.join("link")).unwrap();
    for (path, refused) in [
        ("../../../../store/baseline.sqlite", true),
        ("../../../../store/baseline.sqlite.lock", true),
        ("../../../../store/baseline.sqlite-wal", true),
        ("../../../../store/baseline.sqlite-journal", true),
        ("../../../../store/baseline.sqlite-shm", true),
        ("../../../../store/.baseline.sqlite.partial", true),
        ("../../../../store/missing/../baseline.sqlite", true),
        ("../../../../link/baseline.sqlite", true),
        // Nextest creates the directories on the way to its report.
        ("../../../../store/baseline.sqlite/junit.xml", true),
        ("../../../../store/baseline.sqlite-wal/junit.xml", true),
        ("../../../../store/baseline.sqlite.lock/a/junit.xml", true),
        (
            "../../../../store/baseline.sqlite-shm/../../junit.xml",
            true,
        ),
        ("../../../../link/baseline.sqlite-journal/junit.xml", true),
        ("../../../../store/other.sqlite", false),
    ] {
        let config = format!("[profile.default.junit]\npath = \"{path}\"\n");
        project.write("ws/.config/nextest.toml", &config);
        if refused {
            // Without the directory, the link leads nowhere yet.
            let report = project.refused_suite(&[], "conflicting-report");
            assert_failure(&report, "profile `default`", "`junit.path`");
            assert_failure(&report, "baseline.sqlite", "`--baseline`");
        } else {
            project.collected();
            assert!(project.store().join("other.sqlite").exists());
        }
    }

    // Another name of the same file.
    fs::hard_link(
        project.store().join("baseline.sqlite"),
        project.base.join("same.sqlite"),
    )
    .unwrap();
    // The lock lies elsewhere.
    let lock = project.store().join("baseline.sqlite.lock");
    fs::rename(&lock, project.base.join("elsewhere.lock")).unwrap();
    symlink("../elsewhere.lock", &lock).unwrap();
    for name in ["same.sqlite", "elsewhere.lock"] {
        let config = format!("[profile.default.junit]\npath = \"../../../../{name}\"\n");
        project.write("ws/.config/nextest.toml", &config);
        let before = (listing(&project.store()), listing(&project.base.join(name)));
        let report = project.stopped("conflicting-report", "intact");
        assert_failure(&report, name, "`junit.path`");
        let after = (listing(&project.store()), listing(&project.base.join(name)));
        assert_eq!(before, after);
    }
}

/// Nextest creates its store as soon as a profile has a report, and Ripple adds one.
// @mara verifies REQ-PUBLISH-BASELINE
// @mara verifies ADR-COLLECT-REPORT
#[test]
fn the_store_of_nextest_never_takes_the_place_of_a_baseline_file() {
    let project = workspace();
    project.collected();
    let store = "[store]\ndir = \"../store/baseline.sqlite-wal\"\n";
    let report = "[profile.default.junit]\npath = \"../../../junit.xml\"\n";
    for config in [store.to_owned(), format!("{store}{report}")] {
        project.write("ws/.config/nextest.toml", &config);
        let report = project.refused_suite(&[], "conflicting-report");
        assert_failure(&report, "baseline.sqlite-wal", "`store.dir`");
    }
}

// @mara verifies REQ-PUBLISH-BASELINE
// @mara verifies ADR-COLLECT-REPORT
#[test]
fn a_collection_never_waits_for_a_pipe_in_the_place_of_the_report() {
    let project = workspace();
    project.collected();
    let pipe = project.base.join("pipe");
    assert!(
        Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .unwrap()
            .success()
    );
    fs::create_dir(project.base.join("directory")).unwrap();
    let before = listing(&project.store());
    // Nextest creates the missing directory first, so the path then leads to the pipe.
    for path in ["pipe", "missing/../pipe", "missing/../directory"] {
        let config = format!("[profile.default.junit]\npath = \"../../../../{path}\"\n");
        project.write("ws/.config/nextest.toml", &config);
        let output = bounded(project.command(&project.root(), &COLLECT));
        let report = project.report(&output);
        assert_stopped(&report, &output, "conflicting-report", "intact");
        assert_failure(&report, "not a regular file", "`junit.path`");
        assert_eq!(before, listing(&project.store()));
        assert!(!project.base.join("missing").exists());
    }
}

// @mara verifies REQ-FULL-COLLECTION
// @mara verifies ADR-RUN-EVIDENCE
#[test]
fn a_collection_accepts_a_tool_configuration_named_like_that_of_ripple() {
    let project = workspace();
    project.write("tool.toml", "[profile.tool]\nretries = 1\n");
    let tool = format!("ripple:{}", project.base.join("tool.toml").display());
    let suite = ["--profile", "tool", "--tool-config-file", &tool];
    let (report, output) = project.collect_suite(&suite);
    assert_eq!(report["outcome"], "success", "{report} {output:?}");
}

/// Ripple checks the report before the build, but nextest reads its configuration after it.
// @mara verifies REQ-PUBLISH-BASELINE
// @mara verifies ADR-COLLECT-REPORT
#[test]
fn a_build_cannot_lead_the_report_of_nextest_to_the_baseline() {
    let mut project = workspace();
    project.write("ws/build.rs", BUILD_SCRIPT);
    project.set("MODE", "");
    project.collected();
    let before = listing(&project.store());
    project.set("MODE", "report");
    let report = project.stopped("conflicting-report", "intact");
    assert_failure(&report, "profile `default`", "`junit.path`");
    assert_eq!(before, listing(&project.store()));

    // Nextest would create this directory even to list the tests.
    fs::remove_dir_all(project.root().join(".config")).unwrap();
    project.set("MODE", "store");
    let report = project.stopped("conflicting-report", "intact");
    assert_failure(&report, "baseline.sqlite-wal", "`store.dir`");
    assert_eq!(before, listing(&project.store()));
}

// @mara verifies REQ-FULL-COLLECTION
// @mara verifies REQ-REFRESH-OUTCOME
// @mara verifies ADR-COLLECTION-INPUTS
#[test]
fn a_commit_during_the_collection_is_a_change() {
    let mut project = checkout();
    project.collected();
    let root = project.root();
    commit(&root);
    let before = listing(&project.store());
    let assert_refused = |project: &Project| {
        let start = git(&root, &["rev-parse", "HEAD"]);
        let report = project.stopped("changed-inputs", "intact");
        assert_ne!(start, git(&root, &["rev-parse", "HEAD"]));
        assert_eq!(report["inputs"], json!(["revision"]), "{report}");
        assert_eq!(report["paths"], json!([]));
        assert_failure(&report, "revision", "Collect again");
        assert_eq!(before, listing(&project.store()));
    };

    // While the tests run.
    project.set("MODE", "commit");
    assert_refused(&project);

    // Between the first look at the checkout and the snapshot, where Cargo resolves the
    // dependencies. The new commit leaves the checkout clean.
    project.set("MODE", "");
    let cargo = project.environment.get(OsStr::new("CARGO")).cloned();
    let cargo = cargo.map_or("cargo".into(), |cargo| cargo.into_string().unwrap());
    let script = format!(
        "#!/bin/sh\ncase \"$*\" in *--all-features*)\n\
         echo moved > notes.txt\n\
         git -c user.name=Test -c user.email=test@example.com commit -qam moved;;\n\
         esac\nexec '{cargo}' \"$@\"\n"
    );
    project.write("bin/cargo", &script);
    let program = project.base.join("bin/cargo");
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    project.set("CARGO", program.to_str().unwrap());
    assert_refused(&project);
}

/// Two readers of a request must not take it for two different workspaces.
// @mara verifies REQ-PUBLISH-BASELINE
// @mara verifies REQ-EXIT-STATUS
#[test]
fn an_ambiguous_request_reads_and_writes_no_workspace() {
    let project = workspace();
    for path in ["Cargo.toml", "src/lib.rs", "src/main.rs", "tests/cases.rs"] {
        let source = fs::read_to_string(project.root().join(path)).unwrap();
        project.write(&format!("other/{path}"), &source);
    }
    let roots = [project.root(), project.base.join("other")];
    for root in &roots {
        let output = project.run(root, &["collect", "--full"]);
        assert!(output.status.success(), "{output:?}");
    }
    let stored = || {
        roots
            .each_ref()
            .map(|root| listing(&root.join("target/ripple")))
    };
    let before = stored();
    let other = "../other/Cargo.toml";
    for (request, option) in [
        (
            &["--manifest-path", other, "--manifest-path"][..],
            "--manifest-path",
        ),
        (
            &["--manifest-path", other, "--manifest-path=Cargo.toml"],
            "--manifest-path",
        ),
        (&["--manifest-path="], "--manifest-path"),
        (&["--manifest-path", other, "--features"], "--features"),
        (
            &["--manifest-path", other, "-P", "a", "--profile=b"],
            "--profile",
        ),
    ] {
        for command in [
            &["collect", "--full", "--json", "--"][..],
            &["status", "--json", "--"],
        ] {
            let output = project.run(&project.root(), &[command, request].concat());
            assert_eq!(output.status.code(), Some(1), "{output:?}");
            let report: Json = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(report["report"], "usage", "{report}");
            assert_eq!(report["outcome"], "invalid-request");
            assert_failure(&report, option, "cargo nextest run --help");
        }
        assert_eq!(before, stored());
    }
}

/// The exit status then says nothing about the baseline, so the message has to.
// @mara verifies ADR-COLLECT-REPORT
#[test]
fn a_result_that_nobody_reads_still_tells_that_the_baseline_is_new() {
    let mut project = workspace();
    let file = project.store().join("baseline.sqlite");
    let lost = |project: &Project, json: &[&str]| {
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        let args = ["collect", "--full", "--baseline", file.to_str().unwrap()];
        let mut command = project.command(&project.root(), &[&args, json].concat());
        let output = command.stdout(writer).output().unwrap();
        assert_eq!(output.status.code(), Some(1));
        String::from_utf8(output.stderr).unwrap()
    };
    for json in [&["--json"][..], &[]] {
        let message = lost(&project, json);
        let published = format!("the new baseline was published at {}", file.display());
        assert!(message.contains(&published), "{message}");
        load(&file).unwrap().unwrap();
        fs::remove_file(&file).unwrap();
    }
    project.set("MODE", "failure");
    let message = lost(&project, &["--json"]);
    assert!(message.contains("cannot write the result"), "{message}");
    assert!(!message.contains("was published"), "{message}");
    assert!(!file.exists());
}
