//! Collects real projects whose tests find files by their place beside the built program. The
//! program writes what it found into a log, so the log and not the report shows what a test saw.

use std::fs::{self, File, Permissions};
use std::io::{BufRead as _, BufReader};
use std::os::unix::fs::{PermissionsExt as _, symlink};
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use rustix::process::{Pid, Signal, kill_process};
use serde_json::{Value as Json, json};

mod common;
use common::{git, write};
#[path = "common/project.rs"]
mod project;
use project::Project;

const RIPPLE: &str = env!("CARGO_BIN_EXE_cargo-ripple");
const FULL: [&str; 3] = ["collect", "--full", "--json"];
const DIFF: [&str; 3] = ["collect", "--diff", "--json"];
const TOOL: &str = "target/tool-1.0/tool";

const LIBRARY: &str = "\
pub fn first() -> u8 { 1 }
pub fn second() -> u8 { 2 }
pub fn other() -> u8 { 3 }
";

/// Takes another path through the library if the file beside it is missing.
const MAIN: &str = r#"
fn main() {
    let program = std::env::current_exe().unwrap();
    app::look(program.parent().unwrap(), &std::env::args().nth(1).unwrap());
}
"#;

const LOOK: &str = r#"
/// Log what lies at `name`, seen from `directory`.
pub fn look(directory: &std::path::Path, name: &str) {
    use std::io::Write as _;
    let found = std::fs::read_to_string(directory.join(name));
    match found.is_ok() {
        true => assert_eq!(second(), 2),
        false => assert_eq!(first(), 1),
    }
    let log = std::path::Path::new(&std::env::var("SCRATCH").unwrap()).join("seen");
    let mut log = std::fs::File::options().create(true).append(true).open(log).unwrap();
    let found = found.unwrap_or_else(|_| "nothing".into());
    log.write_all(format!("{name}: {found}\n").as_bytes()).unwrap();
}
"#;

/// `LOOK` names what the program looks for.
const TESTS: &str = r#"
use std::process::Command;
#[test]
fn looks() {
    for name in std::env::var("LOOK").unwrap().split(' ') {
        let status = Command::new(env!("CARGO_BIN_EXE_app")).arg(name).status();
        assert!(status.unwrap().success());
    }
}
#[test]
fn another() { assert_eq!(app::other(), 3); }
"#;

/// Looks from the place of its own binary. How deep that lies depends on the version of Cargo.
const OWN_TESTS: &str = r#"
#[test]
fn looks_from_its_own_place() {
    let binary = std::env::current_exe().unwrap();
    let profile = binary.ancestors().find(|path| path.ends_with("debug")).unwrap();
    app::look(profile, "../tool-1.0/tool");
}
"#;

/// A clean checkout without an ignore rule for the target directory. The program looks for `look`.
fn project(runtime: &[&str], look: &str) -> Project {
    let mut project = Project::new();
    let root = project.root();
    project.declare(runtime);
    write(&root, "src/lib.rs", &format!("{LIBRARY}{LOOK}"));
    write(&root, "src/main.rs", MAIN);
    write(&root, "tests/cli.rs", TESTS);
    project.write("ws/.gitignore", "Cargo.lock\n");
    git(&root, &["init", "-q"]);
    project.commit();
    project.environment.insert("LOOK".into(), look.into());
    project
}

impl Project {
    fn root(&self) -> PathBuf {
        self.base.join("ws")
    }

    fn declare(&self, runtime: &[&str]) {
        let manifest = format!(
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
             [package.metadata.ripple]\nversion = 1\nruntime = {runtime:?}\n"
        );
        write(&self.root(), "Cargo.toml", &manifest);
    }

    fn commit(&self) {
        git(&self.root(), &["add", "Cargo.toml", "src", "tests"]);
        git(&self.root(), &["add", ".gitignore"]);
        git(
            &self.root(),
            &["commit", "-q", "--allow-empty", "-m", "change"],
        );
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

    fn report(&self, args: &[&str]) -> (Json, Output) {
        let output = self.command(args).output().unwrap();
        let report = serde_json::from_slice(&output.stdout);
        (report.unwrap_or_else(|_| panic!("{output:?}")), output)
    }

    /// Collect and return what the tests saw.
    fn collected(&self, args: &[&str]) -> String {
        let (report, output) = self.report(args);
        assert_eq!(report["outcome"], "success", "{output:?}");
        self.seen()
    }

    /// Collect in vain, before any test starts. Returns the reason.
    fn refused(&self, args: &[&str], cause: &str) -> String {
        let (report, output) = self.report(args);
        assert_eq!(report["cause"], cause, "{output:?}");
        assert_eq!(self.seen(), "", "a test ran");
        let failure = &report["failure"];
        assert_ne!(failure["recovery"], "");
        failure["reason"].as_str().unwrap().to_owned()
    }

    fn seen(&self) -> String {
        let log = self.base.join("seen");
        let text = fs::read_to_string(&log).unwrap_or_default();
        let _ = fs::remove_file(log);
        text
    }

    /// The names of the selected tests.
    fn selected(&self) -> Vec<String> {
        let (report, output) = self.report(&["select", "--json"]);
        assert_eq!(report["selection"], "tests", "{output:?}");
        let tests = report["tests"].as_array().unwrap().iter();
        tests
            .map(|test| test["test"].as_str().unwrap().to_owned())
            .collect()
    }

    /// `select` asks for the full suite because the declared input differs.
    fn assert_input_changed(&self, declared: &str) {
        let (report, output) = self.report(&["select", "--json"]);
        assert_eq!(report["cause"], "incompatible-baseline", "{output:?}");
        let reasons = report["reasons"].as_array().unwrap();
        assert_eq!(reasons.len(), 1, "{reasons:?}");
        assert!(reasons[0].to_string().contains(declared), "{reasons:?}");
    }

    /// The private directory that holds the instrumented build.
    fn private(&self) -> PathBuf {
        let entries = fs::read_dir(self.root().join("target/ripple")).unwrap();
        let mut builds = entries.map(|entry| entry.unwrap().path()).filter(|path| {
            let name = path.file_name().unwrap().to_str().unwrap();
            name.starts_with("build-")
        });
        let build = builds.next().unwrap();
        assert!(builds.next().is_none());
        build
    }

    /// Every file below a directory, with its content.
    fn files(&self, directory: &str) -> Vec<(PathBuf, Vec<u8>)> {
        let mut found = Vec::new();
        let mut pending = vec![self.root().join(directory)];
        while let Some(directory) = pending.pop() {
            for entry in fs::read_dir(directory).unwrap() {
                let path = entry.unwrap().path();
                match path.is_dir() {
                    true => pending.push(path.clone()),
                    false => found.push((path.clone(), fs::read(&path).unwrap())),
                }
            }
        }
        found.sort();
        found
    }
}

// @mara verifies REQ-RUNTIME-FILES
// @mara verifies ADR-RUNTIME-LINKS
#[test]
fn a_collection_shows_its_tests_a_declared_file_beside_the_program() {
    let project = project(&[TOOL], "../tool-1.0/tool");
    let root = project.root();
    write(&root, TOOL, "1");
    write(&root, "tests/own.rs", OWN_TESTS);
    project.commit();
    let before = project.files("target/tool-1.0");

    let twice = |content: &str| format!("../tool-1.0/tool: {content}\n").repeat(2);
    assert_eq!(project.collected(&FULL), twice("1"));
    // Git does not ignore the target directory here, so a placed file could show up in these.
    let (status, _) = project.report(&["status", "--json"]);
    assert_eq!(status["state"], "usable", "{status}");
    let (select, _) = project.report(&["select", "--json"]);
    assert_eq!(select["tests"], json!([]), "{select}");
    assert_eq!(select["changes"], json!([]), "{select}");

    // Nothing changed, so nothing runs. An edit runs the test again, and it finds the file.
    assert_eq!(project.collected(&DIFF), "");
    let library = format!("{LIBRARY}{LOOK}").replace("{ 2 }", "{ 1 + 1 }");
    write(&root, "src/lib.rs", &library);
    assert_eq!(project.selected().len(), 2);
    project.commit();
    assert_eq!(project.collected(&DIFF), twice("1"));

    // The baseline describes the content that the tests saw.
    assert_eq!(project.files("target/tool-1.0"), before);
    write(&root, TOOL, "2");
    project.assert_input_changed(TOOL);
    assert_eq!(project.collected(&DIFF), twice("2"));
    assert_eq!(project.selected(), [""; 0]);
}

/// The program calls `second` only if it finds the declared file.
// @mara verifies REQ-RUNTIME-FILES
#[test]
fn an_edit_of_what_runs_only_with_the_declared_file_selects_the_test() {
    let project = project(&[TOOL], "../tool-1.0/tool");
    write(&project.root(), TOOL, "1");
    let (report, output) = project.report(&FULL);
    assert_eq!(report["outcome"], "success", "{output:?}");
    let broken = format!("{LIBRARY}{LOOK}").replace("{ 2 }", "{ 0 }");
    write(&project.root(), "src/lib.rs", &broken);
    assert_eq!(project.selected(), ["looks"]);
}

// @mara verifies REQ-RUNTIME-FILES
#[test]
fn a_file_beside_the_program_and_a_whole_directory_can_be_declared() {
    let project = project(
        &[
            "target/debug/libaddon.so",
            "target/kit/",
            "target/kit/sub/data",
        ],
        "libaddon.so ../kit/sub/data",
    );
    let root = project.root();
    write(&root, "target/debug/libaddon.so", "addon");
    write(&root, "target/kit/sub/data", "1");
    let seen = "libaddon.so: addon\n../kit/sub/data: 1\n";
    assert_eq!(project.collected(&FULL), seen);
    assert_eq!(project.selected(), [""; 0]);

    // Every part of the directory counts, not only what a test reads.
    let extra = root.join("target/kit/extra");
    fs::write(&extra, "").unwrap();
    project.assert_input_changed("target/kit/");
    let seen = project.collected(&FULL);
    assert_eq!(seen, "libaddon.so: addon\n../kit/sub/data: 1\n");
    fs::set_permissions(&extra, Permissions::from_mode(0o755)).unwrap();
    project.assert_input_changed("target/kit/");
    fs::set_permissions(&extra, Permissions::from_mode(0o644)).unwrap();
    assert_eq!(project.selected(), [""; 0]);
    fs::rename(&extra, root.join("target/kit/renamed")).unwrap();
    project.assert_input_changed("target/kit/");
}

// @mara verifies REQ-RUNTIME-FILES
// @mara verifies ADR-RUNTIME-LINKS
#[test]
fn a_build_output_in_the_place_of_a_declared_path_refuses_the_collection() {
    let project = project(&["target/debug/app"], "app");
    let program = project.root().join("target/debug/app");
    // Whether the ordinary file exists yet makes no difference.
    let reason = project.refused(&FULL, "setup-failed");
    assert!(reason.contains("`target/debug/app`"), "{reason}");
    assert!(!program.exists());
    write(&project.root(), "target/debug/app", "ordinary");
    project.refused(&FULL, "setup-failed");
    assert_eq!(fs::read_to_string(&program).unwrap(), "ordinary");
    let built = project.private().join("target/debug/app");
    assert!(fs::symlink_metadata(&built).unwrap().is_file());

    // A directory with content, and a parent that is no directory.
    for declared in ["target/debug", "target/debug/app/part"] {
        project.declare(&[declared]);
        project.commit();
        let reason = project.refused(&FULL, "setup-failed");
        assert!(reason.contains(&format!("`{declared}`")), "{reason}");
    }
}

// @mara verifies ADR-RUNTIME-LINKS
#[test]
fn a_link_that_ripple_did_not_make_is_kept_and_refuses_the_collection() {
    let project = project(&[TOOL], "../tool-1.0/tool");
    write(&project.root(), TOOL, "1");
    project.collected(&FULL);
    let elsewhere = project.base.join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    let place = project.private().join("target/tool-1.0");
    let link = place.join("tool");

    fs::remove_file(&link).unwrap();
    symlink(&elsewhere, &link).unwrap();
    let reason = project.refused(&FULL, "setup-failed");
    assert!(reason.contains(link.to_str().unwrap()), "{reason}");
    assert_eq!(fs::read_link(&link).unwrap(), elsewhere);

    // A link on the way leads nothing astray either.
    fs::remove_file(&link).unwrap();
    fs::remove_dir(&place).unwrap();
    symlink(&elsewhere, &place).unwrap();
    project.refused(&FULL, "setup-failed");
    assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0);

    fs::remove_file(&place).unwrap();
    assert_eq!(project.collected(&FULL), "../tool-1.0/tool: 1\n");
}

// @mara verifies REQ-RUNTIME-FILES
#[test]
fn a_path_that_is_gone_or_no_longer_declared_leaves_no_link() {
    let project = project(&[TOOL], "../tool-1.0/tool");
    let file = project.root().join(TOOL);
    write(&project.root(), TOOL, "1");
    let place = |directory: &str| project.private().join(directory).join("tool-1.0");
    let is_placed = || ["target", "build"].map(|directory| place(directory).exists());
    assert_eq!(project.collected(&FULL), "../tool-1.0/tool: 1\n");
    assert_eq!(is_placed(), [true; 2]);

    // The tests now take the path without the file, and the baseline describes that one.
    fs::remove_file(&file).unwrap();
    assert_eq!(project.collected(&FULL), "../tool-1.0/tool: nothing\n");
    assert_eq!(is_placed(), [false; 2]);
    let broken = format!("{LIBRARY}{LOOK}").replace("{ 1 }", "{ 0 }");
    write(&project.root(), "src/lib.rs", &broken);
    assert_eq!(project.selected(), ["looks"]);
    write(&project.root(), "src/lib.rs", &format!("{LIBRARY}{LOOK}"));

    fs::write(&file, "2").unwrap();
    assert_eq!(project.collected(&FULL), "../tool-1.0/tool: 2\n");
    project.declare(&[]);
    project.commit();
    assert_eq!(project.collected(&FULL), "../tool-1.0/tool: nothing\n");
    assert_eq!(is_placed(), [false; 2]);
}

/// Otherwise Cargo would write its outputs through the link.
// @mara verifies REQ-RUNTIME-FILES
// @mara verifies ADR-RUNTIME-LINKS
#[test]
fn a_later_build_never_writes_through_the_link_of_a_directory() {
    let project = project(&["target/release/"], "../release/notes");
    write(&project.root(), "target/release/notes", "1");
    let before = project.files("target/release");
    assert_eq!(project.collected(&FULL), "../release/notes: 1\n");
    project.refused(&[&FULL[..], &["--", "--release"]].concat(), "setup-failed");
    assert_eq!(project.files("target/release"), before);
}

// @mara verifies REQ-RUNTIME-FILES
#[test]
fn a_target_or_another_target_directory_moves_the_places_with_it() {
    let host = Command::new("rustc").arg("-vV").output().unwrap();
    let host = String::from_utf8(host.stdout).unwrap();
    let host = host.lines().find_map(|line| line.strip_prefix("host: "));
    let host = host.unwrap();
    let addon = format!("target/{host}/debug/libaddon.so");
    let project = project(&[&addon, TOOL, "out/tool-1.0/tool"], "libaddon.so");
    let root = project.root();
    write(&root, &addon, "addon");
    let args = [&FULL[..], &["--", "--target", host]].concat();
    assert_eq!(project.collected(&args), "libaddon.so: addon\n");

    let mut project = project;
    let look = "../tool-1.0/tool libaddon.so".into();
    project.environment.insert("LOOK".into(), look);
    write(&root, TOOL, "usual");
    write(&root, "out/tool-1.0/tool", "moved");
    let args = [&FULL[..], &["--", "--target-dir", "out"]].concat();
    let seen = "../tool-1.0/tool: moved\nlibaddon.so: nothing\n";
    assert_eq!(project.collected(&args), seen);
}

// @mara verifies REQ-RUNTIME-FILES
#[test]
fn a_declared_directory_without_a_stable_content_is_refused() {
    let project = project(&["target/"], "app");
    let reason = project.refused(&FULL, "unknown-inputs");
    assert!(reason.contains("target"), "{reason}");

    project.declare(&["target/kit"]);
    project.commit();
    write(&project.root(), "target/kit/data", "1");
    symlink("..", project.root().join("target/kit/back")).unwrap();
    let reason = project.refused(&FULL, "unknown-inputs");
    assert!(reason.contains("target/kit/back"), "{reason}");
}

/// The other collection would remove the links that the tests of the first one need.
// @mara verifies ADR-RUNTIME-LINKS
#[test]
fn a_collection_waits_for_another_one_in_its_build_directory() {
    let project = project(&[TOOL], "../tool-1.0/tool");
    write(&project.root(), TOOL, "1");
    project.collected(&FULL);
    let lock = File::open(project.private().join("collection.lock")).unwrap();
    lock.lock().unwrap();

    let mut command = project.command(&FULL);
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut waiting = || {
        let mut ripple = command.spawn().unwrap();
        let mut lines = BufReader::new(ripple.stderr.take().unwrap()).lines();
        assert!(lines.any(|line| line.unwrap().contains("waiting for another collection")));
        (ripple, lines)
    };
    let (ripple, _lines) = waiting();
    let id = Pid::from_child(&ripple);
    kill_process(id, Signal::TERM).unwrap();
    let output = ripple.wait_with_output().unwrap();
    let report: Json = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["cause"], "interrupted");
    assert_eq!(project.seen(), "");

    let (ripple, lines) = waiting();
    lock.unlock().unwrap();
    lines.for_each(drop);
    let output = ripple.wait_with_output().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(project.seen(), "../tool-1.0/tool: 1\n");
}
