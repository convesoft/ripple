//! Collects real projects whose tests find files by their place beside the built program. The
//! program writes what it found into a log, so the log and not the report shows what a test saw.

use std::fs::{self, File};
use std::io::{BufRead as _, BufReader};
use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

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
const ADDON: &str = "target/debug/libaddon.so";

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

/// Like [`project`], with the paths under `built`.
fn building(built: &[&str], look: &str) -> Project {
    let project = project(&[], look);
    project.configure(&format!("built = {built:?}"));
    project.commit();
    project
}

impl Project {
    fn root(&self) -> PathBuf {
        self.base.join("ws")
    }

    fn declare(&self, runtime: &[&str]) {
        self.configure(&format!("runtime = {runtime:?}"));
    }

    fn configure(&self, fields: &str) {
        let manifest = format!(
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
             [package.metadata.ripple]\nversion = 1\n{fields}\n"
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

    fn assert_usable(&self) {
        let (status, output) = self.report(&["status", "--json"]);
        assert_eq!(status["state"], "usable", "{output:?}");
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
fn a_file_beside_the_program_can_be_declared() {
    let project = project(&["target/debug/libaddon.so"], "libaddon.so");
    write(&project.root(), "target/debug/libaddon.so", "addon");
    assert_eq!(project.collected(&FULL), "libaddon.so: addon\n");
    assert_eq!(project.selected(), [""; 0]);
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

    // The program is a parent that is no directory.
    let declared = "target/debug/app/part";
    project.declare(&[declared]);
    project.commit();
    let reason = project.refused(&FULL, "setup-failed");
    assert!(reason.contains(&format!("`{declared}`")), "{reason}");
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

/// Otherwise a build script would write through the link.
// @mara verifies REQ-RUNTIME-FILES
// @mara verifies ADR-RUNTIME-LINKS
#[test]
fn a_later_build_never_writes_through_the_link_of_an_earlier_collection() {
    let project = project(&["target/release/notes"], "../release/notes");
    let root = project.root();
    let script = r#"
fn main() {
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    if let Some(profile) = out.ancestors().find(|path| path.ends_with("release")) {
        std::fs::write(profile.join("notes"), "build").unwrap();
    }
}
"#;
    write(&root, "build.rs", script);
    git(&root, &["add", "build.rs"]);
    project.commit();
    write(&root, "target/release/notes", "1");
    assert_eq!(project.collected(&FULL), "../release/notes: 1\n");
    project.refused(&[&FULL[..], &["--", "--release"]].concat(), "setup-failed");
    let ordinary = fs::read_to_string(root.join("target/release/notes"));
    assert_eq!(ordinary.unwrap(), "1");
}

/// Nextest starts Cargo again after the links exist.
// @mara verifies ADR-RUNTIME-LINKS
#[test]
fn a_build_script_that_writes_through_a_link_leaves_no_baseline() {
    let project = project(&[TOOL], "../tool-1.0/tool");
    let root = project.root();
    let script = r#"
fn main() {
    println!("cargo:rerun-if-changed=never-there");
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let places = out.ancestors().map(|path| path.join("tool-1.0/tool"));
    if let Some(place) = places.into_iter().find(|place| place.is_symlink()) {
        std::fs::write(place, "build").unwrap();
    }
}
"#;
    write(&root, "build.rs", script);
    git(&root, &["add", "build.rs"]);
    project.commit();
    write(&root, TOOL, "1");
    let (report, output) = project.report(&FULL);
    assert_eq!(report["cause"], "changed-inputs", "{output:?}");
    assert_eq!(report["inputs"], json!([format!("runtime:{TOOL}")]));
    assert!(!root.join("target/ripple/baseline.sqlite").exists());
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

// @mara verifies ADR-DECLARED-INPUTS
#[test]
fn a_declared_directory_is_refused() {
    let project = project(&["target/kit"], "../kit");
    let root = project.root();
    fs::create_dir_all(root.join("target/kit")).unwrap();
    let reason = project.refused(&FULL, "unknown-inputs");
    assert!(reason.contains("target/kit"), "{reason}");

    fs::remove_dir(root.join("target/kit")).unwrap();
    write(&root, "target/kit", "1");
    assert_eq!(project.collected(&FULL), "../kit: 1\n");
    assert_eq!(project.selected(), [""; 0]);
    fs::remove_file(root.join("target/kit")).unwrap();
    fs::create_dir(root.join("target/kit")).unwrap();
    let (report, output) = project.report(&["select", "--json"]);
    assert_eq!(report["outcome"], "error", "{output:?}");
    assert_eq!(report["selection"], Json::Null, "{output:?}");
    let reason = report["failure"]["reason"].as_str().unwrap();
    assert!(reason.contains("target/kit"), "{reason}");
    project.refused(&DIFF, "unknown-inputs");
}

/// `..` stays in a declaration, because the directory before it can be a link.
// @mara verifies REQ-RUNTIME-FILES
// @mara verifies ADR-RUNTIME-LINKS
#[test]
fn a_declaration_that_goes_up_again_has_the_place_that_it_resolves_to() {
    let project = project(&["target/kit/sub/../tool"], "../kit/tool");
    let root = project.root();
    write(&root, "target/kit/tool", "1");
    // Without `sub`, the system finds no file at this path.
    assert_eq!(project.collected(&FULL), "../kit/tool: nothing\n");
    fs::create_dir(root.join("target/kit/sub")).unwrap();
    assert_eq!(project.collected(&FULL), "../kit/tool: 1\n");
    assert_eq!(project.selected(), [""; 0]);

    // The path now leads to a file outside the target directory.
    let elsewhere = project.base.join("elsewhere");
    fs::create_dir_all(elsewhere.join("sub")).unwrap();
    fs::write(elsewhere.join("tool"), "2").unwrap();
    fs::remove_dir(root.join("target/kit/sub")).unwrap();
    symlink(elsewhere.join("sub"), root.join("target/kit/sub")).unwrap();
    assert_eq!(project.collected(&FULL), "../kit/tool: nothing\n");
}

// @mara verifies ADR-RUNTIME-LINKS
#[test]
fn a_declaration_through_a_link_keeps_its_place_in_the_target_directory() {
    let project = project(
        &["target/latest/tool", "kit/data"],
        "../latest/tool ../kit-2.0/data",
    );
    let root = project.root();
    write(&root, TOOL, "1");
    write(&root, "target/kit-2.0/data", "2");
    symlink("tool-1.0", root.join("target/latest")).unwrap();
    symlink("target/kit-2.0", root.join("kit")).unwrap();
    git(&root, &["add", "kit"]);
    project.commit();
    let seen = "../latest/tool: 1\n../kit-2.0/data: 2\n";
    assert_eq!(project.collected(&FULL), seen);
}

// @mara verifies ADR-RUNTIME-LINKS
#[test]
fn a_record_that_names_a_path_elsewhere_removes_nothing() {
    let project = project(&[TOOL], "../tool-1.0/tool");
    write(&project.root(), TOOL, "1");
    project.collected(&FULL);
    let private = project.private();
    let record = private.join("links.json");
    let intact = fs::read(&record).unwrap();

    let ripple = private.parent().unwrap().parent().unwrap();
    let absolute = project.base.join("absolute");
    for (entry, path) in [
        ("../../byrelative", ripple.join("byrelative")),
        (absolute.to_str().unwrap(), absolute.clone()),
        ("../../alias", ripple.join("alias")),
        ("target/../../../byrelative", ripple.join("byrelative")),
        ("beside", private.join("beside")),
    ] {
        for list in ["links", "directories"] {
            let mut changed: Json = serde_json::from_slice(&intact).unwrap();
            let entries = changed[list].as_array_mut().unwrap();
            if list == "links" {
                symlink(&project.base, &path).unwrap();
                entries.push(json!({"path": entry, "target": project.base}));
            } else {
                fs::create_dir(&path).unwrap();
                entries.push(json!(entry));
            }
            let changed = changed.to_string();
            fs::write(&record, &changed).unwrap();
            let reason = project.refused(&FULL, "setup-failed");
            assert!(reason.contains(&format!("`{entry}`")), "{reason}");
            let recovery = format!("Remove {}", private.display());
            assert!(reason.contains(&recovery), "{reason}");
            assert_eq!(fs::read_to_string(&record).unwrap(), changed);
            // Not even the valid entries were handled.
            assert!(private.join("target/tool-1.0/tool").is_symlink());
            if list == "links" {
                assert_eq!(fs::read_link(&path).unwrap(), project.base);
                fs::remove_file(&path).unwrap();
            } else {
                fs::remove_dir(&path).unwrap();
            }
        }
    }

    fs::remove_dir_all(&private).unwrap();
    assert_eq!(project.collected(&FULL), "../tool-1.0/tool: 1\n");
}

// @mara verifies ADR-RUNTIME-LINKS
#[test]
fn a_file_or_directory_in_the_place_of_a_recorded_link_is_kept() {
    let project = project(&[TOOL], "../tool-1.0/tool");
    write(&project.root(), TOOL, "1");
    project.collected(&FULL);
    let link = project.private().join("target/tool-1.0/tool");
    fs::remove_file(&link).unwrap();
    fs::write(&link, "own").unwrap();
    project.refused(&FULL, "setup-failed");
    assert_eq!(fs::read_to_string(&link).unwrap(), "own");
    fs::remove_file(&link).unwrap();
    fs::create_dir(&link).unwrap();
    project.refused(&FULL, "setup-failed");
    assert!(link.is_dir());
}

/// The lock of the first baseline would be the one that the collection holds itself.
// @mara verifies ADR-RUNTIME-LINKS
#[test]
fn a_baseline_in_the_place_of_a_private_file_is_refused() {
    let project = project(&[TOOL], "../tool-1.0/tool");
    // Without the declared file there is no `links.json` yet.
    project.collected(&FULL);
    let private = project.private();
    write(&project.root(), TOOL, "1");
    for name in ["collection", "links.json", "links.json.staged"] {
        let baseline = private.join(name);
        let baseline = baseline.to_str().unwrap();
        let args = [&FULL[..], &["--baseline", baseline]].concat();
        let mut command = project.command(&args);
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut ripple = command.spawn().unwrap();
        let deadline = Instant::now() + Duration::from_secs(60);
        while ripple.try_wait().unwrap().is_none() {
            if Instant::now() > deadline {
                ripple.kill().unwrap();
                panic!("the collection does not end with {baseline}");
            }
            thread::sleep(Duration::from_millis(50));
        }
        let output = ripple.wait_with_output().unwrap();
        let report: Json = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["cause"], "setup-failed", "{output:?}");
        let reason = report["failure"]["reason"].as_str().unwrap();
        assert!(reason.contains(baseline), "{reason}");
        assert!(reason.contains("`--baseline`"), "{reason}");
        assert_eq!(project.seen(), "", "a test ran");
        assert!(!private.join(name).exists());
    }
    // Any other name there is fine.
    let baseline = private.join("own.sqlite");
    let args = [&FULL[..], &["--baseline", baseline.to_str().unwrap()]].concat();
    assert_eq!(project.collected(&args), "../tool-1.0/tool: 1\n");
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

// @mara verifies ADR-BUILT-FILES
#[test]
fn a_rebuilt_file_leaves_the_baseline_usable_and_selects_nothing() {
    let project = building(&[ADDON], "libaddon.so");
    let root = project.root();
    let library = format!("{LIBRARY}{LOOK}");
    write(&root, ADDON, "v1");
    assert_eq!(project.collected(&FULL), "libaddon.so: v1\n");
    // Git does not ignore the target directory here, so the file could show up in these.
    let (select, _) = project.report(&["select", "--json"]);
    assert_eq!(select["tests"], json!([]), "{select}");
    assert_eq!(select["changes"], json!([]), "{select}");

    write(&root, "src/lib.rs", &library.replace("{ 3 }", "{ 1 + 2 }"));
    assert_eq!(project.selected(), ["another"]);
    write(&root, ADDON, "v2");
    project.assert_usable();
    assert_eq!(project.selected(), ["another"]);
    write(&root, "src/lib.rs", &library);
    assert_eq!(project.selected(), [""; 0]);
    assert_eq!(project.collected(&DIFF), "");

    // Whatever runs sees the current file.
    write(&root, "src/lib.rs", &library.replace("{ 2 }", "{ 1 + 1 }"));
    assert_eq!(project.selected(), ["looks"]);
    let (run, output) = project.report(&["run", "--json"]);
    assert_eq!(run["outcome"], "success", "{output:?}");
    assert_eq!(run["selection"], "tests", "{run}");
    assert_eq!(project.seen(), "libaddon.so: v2\n");
    project.commit();
    let (diff, output) = project.report(&DIFF);
    assert_eq!(diff["outcome"], "success", "{output:?}");
    assert_eq!(diff["ran"], 1, "{diff}");
    assert_eq!(diff["retained"], 1, "{diff}");
    assert_eq!(project.seen(), "libaddon.so: v2\n");
    write(&root, ADDON, "v3");
    assert_eq!(project.collected(&FULL), "libaddon.so: v3\n");
}

// @mara verifies ADR-BUILT-FILES
#[test]
fn a_missing_built_file_leaves_the_baseline_usable_and_gets_no_link() {
    let project = building(&[ADDON], "libaddon.so");
    let root = project.root();
    write(&root, ADDON, "v1");
    assert_eq!(project.collected(&FULL), "libaddon.so: v1\n");
    let places = ["target", "build"].map(|directory| {
        let place = project.private().join(directory);
        place.join("debug/libaddon.so")
    });
    assert!(places.iter().all(|place| place.is_symlink()));

    fs::remove_dir_all(root.join("target/debug")).unwrap();
    project.assert_usable();
    assert_eq!(project.selected(), [""; 0]);
    let library = format!("{LIBRARY}{LOOK}");
    write(&root, "src/lib.rs", &library.replace("{ 2 }", "{ 1 + 1 }"));
    assert_eq!(project.selected(), ["looks"]);
    write(&root, "src/lib.rs", &library);

    assert_eq!(project.collected(&FULL), "libaddon.so: nothing\n");
    assert!(!places.iter().any(|place| place.is_symlink()));
}

// @mara verifies ADR-BUILT-FILES
// @mara verifies REQ-INPUT-RULES
#[test]
fn a_path_rule_for_the_sources_of_a_built_file_selects_its_tests() {
    let project = building(&[ADDON], "libaddon.so");
    let root = project.root();
    project.configure(&format!(
        "built = [{ADDON:?}]\n[[package.metadata.ripple.rule]]\npaths = [\"addon/**\"]\n\
         filterset = \"test(looks)\""
    ));
    write(&root, "addon/lib.c", "1");
    git(&root, &["add", "addon"]);
    project.commit();
    write(&root, ADDON, "v1");
    project.collected(&FULL);
    write(&root, "addon/lib.c", "2");
    assert_eq!(project.selected(), ["looks"]);
    write(&root, ADDON, "v2");
    assert_eq!(project.selected(), ["looks"]);
}

// @mara verifies ADR-BUILT-FILES
// @mara verifies ADR-CONTEXT-INPUTS
#[test]
fn a_change_to_the_list_of_built_files_makes_the_baseline_incompatible() {
    let project = building(&[ADDON], "libaddon.so");
    write(&project.root(), ADDON, "v1");
    project.collected(&FULL);
    let differing = || {
        let (status, output) = project.report(&["status", "--json"]);
        assert_eq!(status["state"], "incompatible", "{output:?}");
        let reasons = status["reasons"].as_array().unwrap().iter();
        let names = reasons.map(|reason| reason["input"].as_str().unwrap().to_owned());
        names.collect::<Vec<_>>()
    };
    let (built, runtime) = (format!("built:{ADDON}"), format!("runtime:{ADDON}"));
    project.configure("");
    assert_eq!(differing(), [built.as_str()]);
    project.configure(&format!("built = [{ADDON:?}, {TOOL:?}]"));
    assert_eq!(differing(), [format!("built:{TOOL}")]);
    project.declare(&[ADDON]);
    let mut names = differing();
    names.sort();
    assert_eq!(names, [built, runtime]);

    // The other key still compares the content.
    project.commit();
    project.collected(&FULL);
    write(&project.root(), ADDON, "v2");
    project.assert_input_changed(&format!("runtime:{ADDON}"));
}

// @mara verifies ADR-BUILT-FILES
#[test]
fn a_built_path_that_ripple_cannot_link_is_refused() {
    let project = building(&[ADDON], "libaddon.so");
    let root = project.root();
    // No target directory exists yet.
    assert_eq!(project.collected(&FULL), "libaddon.so: nothing\n");
    let refused = |fields: &str, parts: &[&str]| {
        project.configure(fields);
        for args in [&FULL[..], &["select", "--json"], &["status", "--json"]] {
            let (report, output) = project.report(args);
            assert_eq!(report["outcome"], "error", "{output:?}");
            let reason = report["failure"]["reason"].as_str().unwrap();
            for part in parts {
                assert!(reason.contains(part), "{reason}");
            }
        }
        assert_eq!(project.seen(), "", "a test ran");
    };
    for alias in [ADDON, "./target/debug/libaddon.so"] {
        let both = format!("built = [{ADDON:?}]\nruntime = [{alias:?}]");
        refused(&both, &["ripple.built`", ADDON, "`runtime`"]);
    }
    fs::create_dir_all(root.join("kit")).unwrap();
    let absolute = project.base.join("libaddon.so");
    for outside in [
        "kit/libaddon.so",
        "libaddon.so",
        "target",
        "target/../kit/libaddon.so",
        "target/debug/../libaddon.so",
        absolute.to_str().unwrap(),
    ] {
        let place = root.join("target");
        let place = place.to_str().unwrap();
        let fields = format!("built = [{outside:?}]");
        refused(&fields, &["ripple.built`", outside, place, "`runtime`"]);
    }
    // The system resolves `..` only behind a directory that exists.
    for up in ["target/kit/../libaddon.so", "target/../target/libaddon.so"] {
        let fields = format!("built = [{up:?}]");
        for directory in ["target/kit", "target"] {
            fs::create_dir_all(root.join("target/kit")).unwrap();
            refused(&fields, &["ripple.built`", up, "`runtime`"]);
            fs::remove_dir_all(root.join(directory)).unwrap();
            refused(&fields, &["ripple.built`", up, "`runtime`"]);
        }
    }

    let refused = |built: &str, part: &str| {
        project.configure(&format!("built = [{built:?}]"));
        project.commit();
        let reason = project.refused(&FULL, "setup-failed");
        assert!(reason.contains(&format!("`{built}`")), "{reason}");
        assert!(reason.contains(part), "{reason}");
    };
    refused("target/debug/app", "from `built`");
    fs::create_dir_all(root.join("target/kit")).unwrap();
    refused("target/kit", "no regular file");
}

// @mara verifies ADR-BUILT-FILES
#[test]
fn a_built_path_starts_at_the_reported_root_and_can_name_the_requested_target_directory() {
    let project = building(&[ADDON], "libaddon.so");
    let root = project.root();
    fs::rename(root.join(".git"), project.base.join(".git")).unwrap();
    project.write(".gitignore", "cargo-home\nseen\n");
    project.configure("built = [\"ws/target/debug/libaddon.so\", \"ws/out/debug/libaddon.so\"]");
    let refused = project.report(&FULL).0;
    let reason = refused["failure"]["reason"].as_str().unwrap();
    assert!(reason.contains("`ws/out/debug/libaddon.so`"), "{reason}");

    git(
        &project.base,
        &["add", "-A", ".gitignore", "ws/src", "ws/tests"],
    );
    git(&project.base, &["add", "ws/Cargo.toml", "ws/.gitignore"]);
    git(&project.base, &["commit", "-qam", "move"]);
    write(&root, ADDON, "usual");
    write(&root, "out/debug/libaddon.so", "moved");
    let args = [&FULL[..], &["--", "--target-dir", "out"]].concat();
    assert_eq!(project.collected(&args), "libaddon.so: moved\n");
}
