//! Runs `cargo ripple collect --build-dir` on disposable workspaces with the real Cargo, nextest and
//! LLVM tools. The program of the fixture looks for a tool beside itself.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::os::unix::fs::{PermissionsExt as _, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::SystemTime;

use cargo_ripple::baseline::store::{DEFAULT_PATH, load};
use cargo_ripple::baseline::{Baseline, TestCoverage};
use cargo_ripple::build::ArtifactId;
use serde_json::{Value as Json, json};

mod common;
use common::{git, write};
#[path = "common/bounded.rs"]
mod bounded;
use bounded::bounded;
#[path = "common/project.rs"]
mod project;
use project::Project;

const MANIFEST: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";

const LIBRARY: &str = "pub fn first() -> u32 { 1 }\npub fn second() -> u32 { 2 }\n";

const MAIN: &str = r#"fn main() {
    let program = std::env::current_exe().unwrap();
    let tool = program.parent().unwrap().join("../tool-1.0/tool");
    assert!(std::env::var_os("NO_TOOL").is_some() || tool.exists(), "no {}", tool.display());
    if std::env::args().nth(1).is_some() { app::second() } else { app::first() };
}
"#;

const TESTS: &str = r#"use std::process::Command;

#[test]
fn first() {
    assert!(Command::new(env!("CARGO_BIN_EXE_app")).status().unwrap().success());
}

#[test]
fn second() {
    assert!(Command::new(env!("CARGO_BIN_EXE_app")).arg("2").status().unwrap().success());
}
"#;

const TOOL: &str = "tool-1.0/tool";

/// Ripple keeps this file in each directory that it builds in.
const MARK: &str = ".ripple-build-dir";

/// Moves the directory of the programs away and puts a link to `STORE` there, once `STORE` is set.
const REDIRECTING_BUILD_SCRIPT: &str = r#"use std::{env, fs, os::unix::fs::symlink};
fn main() {
    println!("cargo::rerun-if-env-changed=STORE");
    let (Some(store), Some(programs)) = (env::var_os("STORE"), env::var_os("PROGRAMS")) else {
        return;
    };
    for programs in fs::read_dir(programs).unwrap() {
        let programs = programs.unwrap().path();
        let programs = if programs.ends_with("debug") { programs } else { programs.join("target/debug") };
        if programs.is_dir() {
            fs::rename(&programs, programs.with_extension("old")).unwrap();
            symlink(&store, programs).unwrap();
        }
    }
}
"#;

/// The time and the content of each path.
type Files = BTreeMap<PathBuf, (SystemTime, Option<Vec<u8>>)>;

/// A workspace in `ws`, without build output or a tool.
fn workspace(in_git: bool) -> Project {
    let project = Project::new();
    project.checkout("ws", LIBRARY, in_git);
    project
}

/// The same, with a program that needs no tool.
fn plain_workspace(in_git: bool) -> Project {
    let mut project = workspace(in_git);
    project.environment.insert("NO_TOOL".into(), "1".into());
    project
}

fn host() -> String {
    let output = Command::new("rustc").arg("-vV").output().unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    let host = text.lines().find_map(|line| line.strip_prefix("host: "));
    host.unwrap().to_owned()
}

impl Project {
    fn checkout(&self, name: &str, library: &str, in_git: bool) {
        let root = self.base.join(name);
        write(&root, "Cargo.toml", MANIFEST);
        write(&root, "src/lib.rs", library);
        write(&root, "src/main.rs", MAIN);
        write(&root, "tests/cases.rs", TESTS);
        write(&root, ".gitignore", "target/\nCargo.lock\n");
        if in_git {
            git(&root, &["init", "-q"]);
            commit(&root);
        }
    }

    fn root(&self) -> PathBuf {
        self.base.join("ws")
    }

    /// `directory` is relative to the parent of the workspace.
    fn run_in(&self, directory: &str, args: &[&str]) -> (Json, Output) {
        let mut command = Command::new(env!("CARGO_BIN_EXE_cargo-ripple"));
        command
            .arg("ripple")
            .args([args[0], "--json"])
            .args(&args[1..])
            .current_dir(self.base.join(directory))
            .env_clear()
            .envs(&self.environment);
        let output = bounded(command);
        let report = serde_json::from_slice(&output.stdout)
            .unwrap_or_else(|error| panic!("{error}: {output:?}"));
        (report, output)
    }

    fn json(&self, args: &[&str]) -> Json {
        self.run_in("ws", args).0
    }

    /// Collect with success. Returns the report.
    fn collected(&self, args: &[&str]) -> Json {
        let (report, output) = self.run_in("ws", &[&["collect"], args].concat());
        assert_eq!(
            output.status.code(),
            Some(0),
            "{args:?} {report} {output:?}"
        );
        assert_eq!(report["gaps"], json!([]), "{report}");
        report
    }

    fn baseline(&self) -> Baseline {
        load(&self.root().join(DEFAULT_PATH)).unwrap().unwrap()
    }

    /// Every collection with these options is refused and changes nothing. `checkout` holds the
    /// workspace. Returns the last report.
    #[track_caller]
    fn refused_in(&self, checkout: &str, args: &[&str], reason: &str, previous: &str) -> Json {
        let mut last = Json::Null;
        for mode in ["--full", "--diff"] {
            if mode == "--diff" && previous == "absent" {
                continue;
            }
            let before = self.files();
            let (report, output) = self.run_in(checkout, &[&["collect", mode], args].concat());
            assert_eq!(report["cause"], "unusable-build-dir", "{args:?} {report}");
            assert_eq!(report["outcome"], "refused");
            assert_eq!(output.status.code(), Some(2));
            let failure = &report["failure"];
            assert_eq!(failure["previous_baseline"], previous);
            let text = failure["reason"].as_str().unwrap();
            assert!(text.contains(reason), "{args:?} {text}");
            let recovery = failure["recovery"].as_str().unwrap();
            assert!(recovery.contains("`--build-dir`"), "{recovery}");
            self.assert_unchanged(&before, args);
            last = report;
        }
        last
    }

    #[track_caller]
    fn refused(&self, directory: &str, reason: &str, previous: &str) {
        self.refused_in("ws", &["--build-dir", directory], reason, previous);
    }

    /// Compare without printing the files, since they can be large.
    #[track_caller]
    fn assert_unchanged(&self, before: &Files, context: &[&str]) {
        let after = self.files();
        let paths: BTreeSet<_> = before.keys().chain(after.keys()).collect();
        let changed = paths
            .into_iter()
            .filter(|path| before.get(*path) != after.get(*path));
        let changed: Vec<_> = changed.collect();
        assert!(changed.is_empty(), "{context:?} changed {changed:?}");
    }

    /// Build the checkout as a user would, into `directory`.
    fn build_ordinary(&self, checkout: &str, directory: &str) {
        let mut command = Command::new(&self.environment[std::ffi::OsStr::new("CARGO")]);
        command
            .args(["build", "--target-dir", directory])
            .current_dir(self.base.join(checkout))
            .env_clear()
            .envs(&self.environment);
        let output = command.output().unwrap();
        assert!(output.status.success(), "{output:?}");
    }

    /// Everything below the directory of the project, except for the home of Cargo.
    fn files(&self) -> Files {
        let mut found = BTreeMap::new();
        let mut pending = vec![self.base.clone()];
        while let Some(path) = pending.pop() {
            let metadata = fs::symlink_metadata(&path).unwrap();
            if metadata.is_dir() && !path.ends_with("cargo-home") {
                let entries = fs::read_dir(&path).unwrap();
                pending.extend(entries.map(|entry| entry.unwrap().path()));
            }
            let content = metadata.is_file().then(|| fs::read(&path).unwrap());
            found.insert(path, (metadata.modified().unwrap(), content));
        }
        found
    }
}

fn commit(root: &Path) {
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "--allow-empty", "-m", "change"]);
}

/// The functions of the library that each test ran. Every test must have complete coverage and have
/// started the program.
fn functions(baseline: &Baseline) -> BTreeMap<String, BTreeSet<String>> {
    let tests = baseline.tests.iter().map(|(test, evidence)| {
        let TestCoverage::Complete(hits) = &evidence.coverage else {
            panic!("{test}: {evidence:?}");
        };
        let mut programs = hits.programs.iter();
        assert!(programs.any(|id| matches!(id, ArtifactId::Executable { .. })));
        let items = hits.items.keys();
        let items = items.filter(|item| item.source.as_path() == Path::new("src/lib.rs"));
        let names = items.map(|item| item.qualified_name.clone()).collect();
        (test.name.clone(), names)
    });
    tests.collect()
}

fn ran(tests: &[(&str, &[&str])]) -> BTreeMap<String, BTreeSet<String>> {
    let tests = tests.iter().map(|(test, functions)| {
        let functions = functions.iter().map(|name| (*name).to_owned());
        ((*test).to_owned(), functions.collect())
    });
    tests.collect()
}

fn names(tests: &Json) -> Vec<&str> {
    let tests = tests.as_array().unwrap().iter();
    tests.map(|test| test["test"].as_str().unwrap()).collect()
}

// @mara verifies REQ-BUILD-DIRECTORY
// @mara verifies ADR-BUILD-DIRECTORY
#[test]
fn a_program_finds_the_files_that_the_caller_put_beside_it() {
    let project = workspace(true);
    let root = project.root();
    write(&root, format!("target/{TOOL}"), "");
    let (report, output) = project.run_in("ws", &["run"]);
    assert_eq!(output.status.code(), Some(0), "{report} {output:?}");
    // Without the option, nobody can know the directory in advance.
    let (report, output) = project.run_in("ws", &["collect", "--full"]);
    assert_eq!(report["cause"], "tests-failed", "{output:?}");

    let own = [
        format!("target/coverage/{TOOL}"),
        "target/coverage/debug/addon.so".into(),
    ];
    for file in &own {
        write(&root, file, "of the caller");
    }
    let read = |file: &String| {
        let path = root.join(file);
        (
            fs::metadata(&path).unwrap().modified().unwrap(),
            fs::read(path).unwrap(),
        )
    };
    let before = own.each_ref().map(read);
    let program = root.join("target/coverage/debug/app");
    for (directory, args) in [
        ("ws", ["--full", "--build-dir", "target/coverage"]),
        // A relative path starts from the current directory.
        ("ws/src", ["--full", "--build-dir", "../target/coverage"]),
        ("ws", ["--diff", "--build-dir", "target/coverage"]),
    ] {
        let (report, output) = project.run_in(directory, &[&["collect"], &args[..]].concat());
        assert_eq!(output.status.code(), Some(0), "{report} {output:?}");
        assert_eq!(report["gaps"], json!([]));
        assert!(program.exists());
    }
    assert_eq!(own.each_ref().map(read), before);
    let expected = [("first", &["first"][..]), ("second", &["second"])];
    assert_eq!(functions(&project.baseline()), ran(&expected));
}

/// Nothing is written for any of these, with and without a baseline.
// @mara verifies REQ-BUILD-DIRECTORY
// @mara verifies ADR-BUILD-DIRECTORY
// @mara verifies ADR-COLLECT-REPORT
#[test]
fn a_directory_in_a_place_that_others_use_is_refused_before_anything_is_written() {
    let project = plain_workspace(false);
    let root = project.root();
    symlink("target", root.join("to-target")).unwrap();
    symlink("target/ripple", root.join("to-store")).unwrap();
    symlink("src/lib.rs", root.join("to-file")).unwrap();
    symlink("..", root.join("to-parent")).unwrap();
    symlink("src", root.join("to-src")).unwrap();
    let absolute = root.join("target").display().to_string();
    let ordinary = "ordinary builds";
    let reserved = "is a name that Cargo or Ripple uses";
    let inside = "lies in the checkout";
    let file = "is not a directory";
    let dangling = "leads to nothing";
    for previous in ["absent", "intact"] {
        if previous == "intact" {
            project.collected(&["--full"]);
        }
        for (directory, reason) in [
            ("target", ordinary),
            (&*absolute, ordinary),
            (".", ordinary),
            ("..", ordinary),
            ("to-parent", ordinary),
            ("target/ripple", reserved),
            ("target/ripple/a", reserved),
            ("target/ripple/.baseline.sqlite.partial", reserved),
            ("target/debug", reserved),
            ("target/release/a", reserved),
            ("target/aarch64-unknown-linux-gnu", reserved),
            ("src", inside),
            ("made/new", inside),
            ("to-src/new", inside),
            ("missing/../target/a", "`..` after"),
            ("src/lib.rs", file),
            ("src/lib.rs/a", file),
            ("to-file", file),
            ("../50%", "`%`"),
        ] {
            project.refused(directory, reason, previous);
        }
        // Before the first build, these links lead to nothing.
        let absent = previous == "absent";
        let reason = |found| if absent { dangling } else { found };
        project.refused("to-target", reason(ordinary), previous);
        project.refused("to-store", reason(reserved), previous);
    }

    // The settings of the request decide which directories are taken.
    let request = ["--build-dir", "../out", "--", "--target-dir", "../out/a"];
    project.refused_in("ws", &request, ordinary, "intact");
    let store = "belongs to the baseline";
    for (directory, baseline) in [
        ("../out", "../out/a.sqlite"),
        ("../out/a.sqlite", "../out/a.sqlite"),
        ("../out/a.sqlite-wal/b", "../out/a.sqlite"),
    ] {
        let request = ["--build-dir", directory, "--baseline", baseline];
        project.refused_in("ws", &request, store, "absent");
    }
    project.write(
        "ws/.cargo/config.toml",
        "[build]\nbuild-dir = \"../between\"\n",
    );
    project.refused("../between", ordinary, "intact");
    let config = format!(
        "[build]\ntarget-dir = \"{}/elsewhere\"\n",
        project.base.display()
    );
    project.write("ws/.cargo/config.toml", &config);
    project.refused(".", "holds sources", "intact");
}

/// Files below the chosen directory would stop being inputs, so an edit to one would select nothing.
// @mara verifies REQ-BUILD-DIRECTORY
// @mara verifies ADR-BUILD-DIRECTORY
// @mara verifies ADR-COLLECTION-INPUTS
#[test]
fn a_directory_of_inputs_is_refused_and_stays_watched() {
    for in_git in [true, false] {
        // The checkout can be larger than the workspace.
        let mut project = Project::new();
        project.environment.insert("NO_TOOL".into(), "1".into());
        project.checkout("repo/ws", LIBRARY, false);
        for directory in ["repo/ws/assets", "repo/assets"] {
            project.write(&format!("{directory}/data.txt"), "1");
        }
        write(&project.base, format!("repo/ws/target/{TOOL}"), "");
        write(&project.base, format!("repo/ws/target/coverage/{TOOL}"), "");
        if in_git {
            git(&project.base.join("repo"), &["init", "-q"]);
            commit(&project.base.join("repo"));
        }
        let args = ["collect", "--full", "--build-dir", "target/coverage"];
        let (report, output) = project.run_in("repo/ws", &args);
        assert_eq!(output.status.code(), Some(0), "{report} {output:?}");
        let mut watched = vec!["assets"];
        watched.extend(in_git.then_some("../assets"));
        for directory in &watched {
            let args = ["--build-dir", directory];
            project.refused_in("repo/ws", &args, "lies in the checkout", "intact");
        }
        // No rule covers these files, so an edit selects every test or asks for the full suite.
        for directory in watched {
            let file = project
                .base
                .join("repo/ws")
                .join(directory)
                .join("data.txt");
            fs::write(&file, "2").unwrap();
            let report = project.run_in("repo/ws", &["select"]).0;
            let tests = report["tests"].as_array();
            assert!(
                tests.is_none_or(|tests| tests.len() == 2),
                "{directory} {report}"
            );
            fs::write(&file, "1").unwrap();
        }
    }
}

/// A program that an ordinary build left there has no coverage. A test that starts it would keep
/// complete coverage, and a later change to that program would select nothing.
// @mara verifies REQ-BUILD-DIRECTORY
// @mara verifies ADR-BUILD-DIRECTORY
#[test]
fn a_directory_with_the_outputs_of_an_ordinary_build_is_refused() {
    let project = plain_workspace(false);
    project.checkout("other", LIBRARY, false);
    write(
        &project.base.join("other"),
        "src/bin/helper.rs",
        "fn main() {}\n",
    );
    project.write(
        "ws/tests/cases.rs",
        r#"#[test]
fn starts_the_helper_beside_the_program() {
    let helper = std::path::Path::new(env!("CARGO_BIN_EXE_app")).with_file_name("helper");
    assert!(std::process::Command::new(helper).status().unwrap().success());
}
"#,
    );
    let host = host();
    project.build_ordinary("other", "../out");
    project.build_ordinary("other", "../below/tool/deeper");
    let leftovers = "outputs of another build";
    project.refused("../out", leftovers, "absent");
    project.refused(&format!("../out/{host}"), leftovers, "absent");
    project.refused("../out/debug/a", leftovers, "absent");
    project.refused("../below", leftovers, "absent");
    // The files that name the build can be gone.
    for name in [".rustc_info.json", "CACHEDIR.TAG"] {
        fs::remove_file(project.base.join("out").join(name)).unwrap();
    }
    for entry in fs::read_dir(project.base.join("out/debug")).unwrap() {
        let path = entry.unwrap().path();
        if path
            .file_name()
            .unwrap()
            .as_encoded_bytes()
            .starts_with(b".")
        {
            fs::remove_file(path).unwrap();
        }
    }
    project.refused("../out", leftovers, "absent");

    // An ordinary build can also come after a collection.
    project.write("ws/tests/cases.rs", TESTS);
    project.collected(&["--full", "--build-dir", "../own"]);
    project.build_ordinary("other", "../own");
    project.refused("../own", leftovers, "intact");
}

/// Two checkouts would replace each other's programs.
// @mara verifies REQ-BUILD-DIRECTORY
// @mara verifies ADR-BUILD-DIRECTORY
// @mara verifies REQ-INSTRUMENTATION
#[test]
fn a_directory_belongs_to_one_checkout() {
    let project = plain_workspace(false);
    project.checkout("other", LIBRARY, false);
    let host = host();
    let for_host = ["--full", "--build-dir", "../out", "--", "--target", &*host];
    project.collected(&for_host);
    project.collected(&["--full", "--build-dir", "../nested/below"]);
    // The usual directory.
    project.collected(&["--full"]);
    let builds = fs::read_dir(project.root().join("target/ripple")).unwrap();
    let mut builds = builds.map(|entry| entry.unwrap().file_name().into_string().unwrap());
    let usual = builds.find(|name| name.starts_with("build-")).unwrap();

    let refused = |checkout: &str, directory: &str, reason: &str, previous: &str| {
        project.refused_in(checkout, &["--build-dir", directory], reason, previous);
    };
    let other = "belongs to the checkout at";
    refused("other", "../out", other, "absent");
    refused("other", &format!("../out/{host}"), other, "absent");
    refused("other", "../out/debug/a/b", other, "absent");
    refused("other", "../nested", other, "absent");
    for below in ["/target", &*format!("/target/{host}")] {
        let directory = format!("../ws/target/ripple/{usual}{below}");
        refused("other", &directory, other, "absent");
    }
    let outputs = "outputs of another build";
    for directory in [
        "target",
        "target/ripple",
        &*format!("target/ripple/{usual}"),
    ] {
        refused("other", &format!("../ws/{directory}"), outputs, "absent");
    }
    // Without the files of Cargo, the mark alone protects them.
    fs::remove_file(project.root().join("target/.rustc_info.json")).unwrap();
    refused("other", "../ws/target/ripple", other, "absent");
    refused(
        "other",
        &format!("../ws/target/ripple/{usual}"),
        other,
        "absent",
    );
    // The outputs of one checkout can collide too.
    refused("ws", &format!("../out/{host}"), other, "intact");
    refused("ws", "../nested", other, "intact");

    // Its own directory still works, and so does another one for the other checkout.
    project.collected(&for_host);
    let args = ["collect", "--full", "--build-dir", "../out-2"];
    let (report, output) = project.run_in("other", &args);
    assert_eq!(output.status.code(), Some(0), "{report} {output:?}");

    // The usual directory of a checkout can lie in a claimed one.
    project.checkout("out-2/third", LIBRARY, false);
    let (report, _) = project.run_in("out-2/third", &["collect", "--full"]);
    assert_eq!(report["cause"], "unusable-build-dir", "{report}");
}

/// The system creates `missing` on the way and then enters the directory of the baseline.
// @mara verifies REQ-BUILD-DIRECTORY
// @mara verifies ADR-BUILD-DIRECTORY
#[test]
fn a_path_that_depends_on_a_missing_directory_is_refused() {
    let project = plain_workspace(false);
    let root = project.root();
    write(&root, "file", "of the caller");
    symlink("missing/../target", root.join("jump")).unwrap();
    symlink("missing/../../out", root.join("jump-out")).unwrap();
    symlink("circle", root.join("circle")).unwrap();
    // Nothing exists yet, not even a lockfile.
    project.refused("missing/../file", "`..` after", "absent");
    project.refused("../missing/../out", "`..` after", "absent");
    project.collected(&["--full"]);
    write(&root, "target/ripple/CACHEDIR.TAG", "of the caller");
    for link in ["jump", "jump/ripple", "jump-out", "jump-out/a"] {
        project.refused(link, "leads to nothing", "intact");
    }
    project.refused("circle", "circle", "intact");

    // A link to a directory is fine, and a mark of the caller stays.
    write(&project.base, "real/CACHEDIR.TAG", "of the caller");
    symlink("../real", root.join("to-real")).unwrap();
    project.collected(&["--full", "--build-dir", "to-real/../real"]);
    let tag = fs::read_to_string(project.base.join("real/CACHEDIR.TAG")).unwrap();
    assert_eq!(tag, "of the caller");
}

/// Cargo follows a link in place of a directory and replaces what has the name of an output there.
/// The baseline has the name of the program here.
// @mara verifies REQ-BUILD-DIRECTORY
// @mara verifies ADR-BUILD-DIRECTORY
// @mara verifies REQ-PUBLISH-BASELINE
#[test]
fn a_directory_whose_outputs_lead_elsewhere_is_refused() {
    let project = plain_workspace(false);
    let base = &project.base;
    let host = host();
    let store = base.join("store");
    let baseline = ["--baseline", "../store/app"];
    project.collected(&[&["--full"], &baseline[..]].concat());
    // One directory is new to Ripple. The other holds an earlier collection.
    let claimed = [&["--full", "--build-dir", "../claimed"], &baseline[..]].concat();
    project.collected(&claimed);
    let refused = |directory: &str, options: &[&str]| {
        let directory = format!("../{directory}");
        let args = [&["--build-dir", &directory], &baseline[..], options].concat();
        project.refused_in("ws", &args, "would leave the directory", "intact");
    };
    for directory in ["new", "claimed"] {
        for (place, options) in [
            ("debug", &[][..]),
            ("debug/examples", &[]),
            ("ripple", &[]),
            (&*host, &["--", "--target", &*host]),
            (&*format!("{host}/debug"), &["--", "--target", &*host]),
            ("custom", &["--", "--cargo-profile", "custom"]),
        ] {
            let link = base.join(directory).join(place);
            fs::create_dir_all(link.parent().unwrap()).unwrap();
            let saved = base.join("saved");
            let had = fs::rename(&link, &saved).is_ok();
            symlink(&store, &link).unwrap();
            refused(directory, options);
            fs::remove_file(&link).unwrap();
            if had {
                fs::rename(&saved, &link).unwrap();
            }
        }
        // Cargo writes this file in place.
        let record = base.join(directory).join("debug/app.d");
        let _ = fs::remove_file(&record);
        symlink(store.join("app"), &record).unwrap();
        refused(directory, &[]);
        fs::remove_file(&record).unwrap();
        fs::hard_link(store.join("app"), &record).unwrap();
        refused(directory, &[]);
        fs::remove_file(&record).unwrap();
    }

    // Links to files and tools of the caller are fine, whatever their targets are.
    write(base, "elsewhere/souffle/tool", "");
    write(base, "elsewhere/addon.so", "of the caller");
    symlink("../elsewhere/souffle", base.join("new/tool-1.0")).unwrap();
    symlink("../../elsewhere/addon.so", base.join("new/debug/addon.so")).unwrap();
    project.collected(&[&["--full", "--build-dir", "../new"], &baseline[..]].concat());
    let addon = fs::read_to_string(base.join("elsewhere/addon.so")).unwrap();
    assert_eq!(addon, "of the caller");
}

/// No check before the build can see this. The report must not call the baseline intact, and no test
/// may run.
// @mara verifies ADR-BUILD-DIRECTORY
// @mara verifies ADR-COLLECT-REPORT
#[test]
fn a_build_that_redirects_its_outputs_stops_the_collection() {
    // The place of the programs, the place that the script leads them to, and the cause.
    for (options, programs, store, cause) in [
        (
            &["--build-dir", "../out"][..],
            "out",
            "store",
            "unreadable-baseline",
        ),
        (
            &["--build-dir", "../out"],
            "out",
            "elsewhere",
            "unusable-build-dir",
        ),
        (&[], "ws/target/ripple", "store", "unreadable-baseline"),
    ] {
        let mut project = plain_workspace(false);
        project.write("ws/build.rs", REDIRECTING_BUILD_SCRIPT);
        project.write(
            "ws/tests/cases.rs",
            "#[test]\nfn runs() {\n    let ran = std::env::var(\"SCRATCH\").unwrap() + \"/ran\";\n    \
             std::fs::write(ran, \"\").unwrap();\n}\n",
        );
        fs::create_dir(project.base.join("elsewhere")).unwrap();
        let args = [&["--full", "--baseline", "../store/app"], options].concat();
        project.collected(&args);
        fs::remove_file(project.base.join("ran")).unwrap();
        for (name, path) in [("STORE", store), ("PROGRAMS", programs)] {
            let path = project.base.join(path);
            project.environment.insert(name.into(), path.into());
        }
        let report = project.json(&[&["collect"], &args[..]].concat());
        assert_eq!(report["cause"], cause, "{report}");
        let baseline = load(&project.base.join("store/app"));
        let state = if baseline.is_ok() {
            "intact"
        } else {
            "unverified"
        };
        assert_eq!(state == "intact", store == "elsewhere");
        assert_eq!(report["failure"]["previous_baseline"], state);
        assert!(!project.base.join("ran").exists(), "{report}");
    }
}

/// The build fails here, so nothing else would look at the baseline again.
// @mara verifies ADR-COLLECT-REPORT
#[test]
fn a_failure_never_calls_a_changed_baseline_intact() {
    let project = plain_workspace(false);
    project.collected(&["--full"]);
    let baseline = project.root().join(DEFAULT_PATH);
    let script = |action: &str| {
        let path = baseline.display();
        let script =
            format!("fn main() {{ let path = \"{path}\"; {action}.unwrap(); panic!() }}\n");
        project.write("ws/build.rs", &script);
    };
    script("std::fs::write(path, \"other\")");
    let report = project.json(&["collect", "--full"]);
    assert_eq!(report["cause"], "build-failed", "{report}");
    assert_eq!(report["failure"]["previous_baseline"], "unverified");

    fs::remove_file(&baseline).unwrap();
    project.write("ws/build.rs", "fn main() {}\n");
    project.collected(&["--full"]);
    script("std::fs::remove_file(path)");
    let report = project.json(&["collect", "--full"]);
    assert_eq!(report["cause"], "build-failed", "{report}");
    assert_eq!(report["failure"]["previous_baseline"], "absent");
}

/// The program runs one function or the other, depending on the content of the tool beside it.
/// `run` and `select` look at the tool in the ordinary target directory.
// @mara verifies REQ-BUILD-DIRECTORY
// @mara verifies ADR-BUILD-DIRECTORY
// @mara verifies ADR-DECLARED-INPUTS
#[test]
fn a_baseline_fits_only_if_both_directories_held_the_same_declared_files() {
    let ordinary = "ws/target/tool-1.0/tool";
    let chosen = "out/tool-1.0/tool";
    for name in [
        "target/tool-1.0/tool",
        "to-target/tool-1.0/tool",
        "<absolute>",
    ] {
        let project = Project::new();
        let root = project.root();
        project.checkout("ws", LIBRARY, false);
        let absolute = project.base.join(ordinary).display().to_string();
        let name = name.replace("<absolute>", &absolute);
        project.write(
            "ws/Cargo.toml",
            &format!(
                "{MANIFEST}\n[package.metadata.ripple]\nversion = 1\nruntime = [\"{name}\"]\n"
            ),
        );
        project.write(
            "ws/src/main.rs",
            r#"fn main() {
    let program = std::env::current_exe().unwrap();
    let tool = program.parent().unwrap().join("../tool-1.0/tool");
    if std::fs::read(tool).is_ok_and(|tool| tool == b"second") { app::second() } else { app::first() };
}
"#,
        );
        symlink("target", root.join("to-target")).unwrap();
        fs::create_dir(root.join("target")).unwrap();
        let put = |path: &str, content: Option<&str>| match content {
            Some(content) => project.write(path, content),
            None => drop(fs::remove_file(project.base.join(path))),
        };
        let states = [Some("first"), Some("second"), None];
        for (one, other) in [(0, 1), (0, 2), (2, 1)] {
            put(chosen, states[one]);
            put(ordinary, states[other]);
            project.collected(&["--full", "--build-dir", "../out"]);
            let status = project.json(&["status"]);
            assert_eq!(status["state"], "incompatible", "{name} {status}");
            let input = format!("runtime:{name}");
            assert_eq!(status["reasons"][0]["input"], json!(input), "{status}");
            let select = project.json(&["select"]);
            assert_eq!(select["outcome"], "no-safe-selection", "{select}");
            // A test can also read the ordinary file, which was another one during the collection.
            put(ordinary, states[one]);
            assert_eq!(project.json(&["status"])["state"], "incompatible");
            // The same files as before still describe one collection.
            put(ordinary, states[other]);
            let report = project.collected(&["--diff", "--build-dir", "../out"]);
            assert_eq!(
                (&report["ran"], &report["reasons"]),
                (&json!(0), &json!([]))
            );
        }

        // As a caller would do it, with one tool in both places.
        write(&project.base, "store/tool", "second");
        for directory in ["ws/target", "out"] {
            let directory = project.base.join(directory).join("tool-1.0");
            fs::remove_dir_all(&directory).unwrap();
            symlink(project.base.join("store"), directory).unwrap();
        }
        project.collected(&["--full", "--build-dir", "../out"]);
        assert_eq!(project.json(&["select"])["tests"], json!([]));
        write(&root, "src/lib.rs", &LIBRARY.replace("{ 2 }", "{ 3 }"));
        assert_eq!(
            names(&project.json(&["select"])["tests"]),
            ["first", "second"]
        );
        project.write("store/tool", "third");
        assert_eq!(project.json(&["status"])["state"], "incompatible");
    }
}

/// Opening a pipe would wait for a writer, whatever signal comes.
// @mara verifies REQ-BUILD-DIRECTORY
// @mara verifies ADR-BUILD-DIRECTORY
// @mara verifies ADR-INTERRUPTION
#[test]
fn a_pipe_in_place_of_a_file_of_ripple_is_refused() {
    let project = plain_workspace(false);
    let pipe = |path: &str| {
        let path = project.base.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        assert!(Command::new("mkfifo").arg(path).status().unwrap().success());
    };
    pipe("one/ripple/lock");
    project.refused("../one", "ripple", "absent");
    pipe(&format!("two/{MARK}"));
    project.refused("../two", "is not a regular file", "absent");
    write(&project.base, "file", "of the caller");
    fs::create_dir(project.base.join("three")).unwrap();
    symlink("../file", project.base.join("three").join(MARK)).unwrap();
    project.refused("../three", "is not a regular file", "absent");
    write(&project.base, format!("four/{MARK}"), "of the caller");
    project.refused("../four", "cannot read", "absent");
    pipe("five/debug/app");
    project.refused("../five", "outputs of another build", "absent");
}

/// The test of the fixture looks at the lock, so it is held while the tests run.
// @mara verifies ADR-BUILD-DIRECTORY
#[test]
fn a_directory_that_another_collection_uses_is_refused() {
    let project = plain_workspace(false);
    project.write(
        "ws/tests/cases.rs",
        &format!(
            "#[test]\nfn the_collection_holds_the_lock() {{\n    \
             let mark = std::env::var(\"SCRATCH\").unwrap() + \"/out/{MARK}\";\n    \
             let mark = std::fs::File::open(mark).unwrap();\n    \
             assert!(mark.try_lock().is_err());\n}}\n"
        ),
    );
    let args = ["--full", "--build-dir", "../out"];
    project.collected(&args);
    let lock = File::open(project.base.join("out").join(MARK)).unwrap();
    lock.lock().unwrap();
    project.refused("../out", "another collection", "intact");
    drop(lock);
    project.collected(&args);
    // A collection that was killed before it wrote the mark leaves an empty file.
    project.write("ws/tests/cases.rs", TESTS);
    write(&project.base, format!("empty/{MARK}"), "");
    project.collected(&["--full", "--build-dir", "../empty"]);
}

/// Ripple removes what it created if it cannot go on.
// @mara verifies ADR-BUILD-DIRECTORY
#[test]
fn a_directory_that_cannot_be_read_or_written_is_refused() {
    let project = plain_workspace(false);
    let closed = project.base.join("closed");
    let inner = closed.join("inner");
    fs::create_dir_all(&inner).unwrap();
    let mode = |path: &Path, mode| {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    };
    mode(&closed, 0o500);
    project.refused("../closed", "cannot", "absent");
    project.refused("../closed/a/b", "cannot", "absent");
    mode(&closed, 0o700);
    let before = project.files();
    mode(&inner, 0o000);
    let report = project.json(&["collect", "--full", "--build-dir", "../closed"]);
    assert_eq!(report["cause"], "unusable-build-dir", "{report}");
    mode(&inner, 0o700);
    project.assert_unchanged(&before, &["closed"]);
}

/// A selection never names a directory, so a baseline must not depend on it.
// @mara verifies REQ-BUILD-DIRECTORY
// @mara verifies ADR-BUILD-DIRECTORY
#[test]
fn a_baseline_is_reused_whatever_directory_built_it() {
    let project = workspace(true);
    let root = project.root();
    for directory in ["target", "target/a", "target/b"] {
        write(&root, format!("{directory}/{TOOL}"), "");
    }
    project.collected(&["--full", "--build-dir", "target/a"]);
    let first = project.baseline();
    assert_eq!(project.json(&["status"])["state"], "usable");
    assert_eq!(project.json(&["select"])["tests"], json!([]));

    // The change selects one test, whatever directory runs it.
    write(&root, "src/lib.rs", &LIBRARY.replace("{ 1 }", "{ 3 }"));
    commit(&root);
    assert_eq!(names(&project.json(&["select"])["tests"]), ["first"]);
    let report = project.json(&["run"]);
    assert_eq!(
        (&report["outcome"], &report["executed"]),
        (&json!("success"), &json!(1))
    );

    // A directory without the tool fails the test and stores nothing.
    for args in [&["--diff"][..], &["--diff", "--build-dir", "target/c"]] {
        let report = project.json(&[&["collect"], args].concat());
        assert_eq!(report["cause"], "tests-failed", "{report}");
        assert_eq!(names(&report["failed"]), ["first"]);
        assert_eq!(project.baseline().identity(), first.identity());
    }
    let report = project.collected(&["--diff", "--build-dir", "target/b"]);
    assert_eq!(
        (&report["ran"], &report["retained"]),
        (&json!(1), &json!(1))
    );
    assert_eq!(
        (&report["reasons"], &report["fallback_paths"]),
        (&json!([]), &json!([]))
    );
    let refreshed = project.baseline();
    assert_eq!(refreshed.context, first.context);
    assert_eq!(functions(&refreshed), functions(&first));

    // The build of the first directory is older than the change.
    let report = project.collected(&["--full", "--build-dir", "target/a"]);
    assert_eq!(report["result"], "unchanged-coverage", "{report}");
    // Nothing is affected, so the default directory needs no tool.
    assert_eq!(project.collected(&["--diff"])["ran"], 0);
}

// @mara verifies REQ-BUILD-DIRECTORY
// @mara verifies ADR-BUILD-DIRECTORY
// @mara verifies ADR-COLLECTION-INPUTS
#[test]
fn the_files_in_the_chosen_directory_are_no_inputs_of_a_collection() {
    for in_git in [true, false] {
        let project = plain_workspace(in_git);
        let root = project.root();
        // Neither a cache mark nor an ignore rule covers the target directory.
        write(&root, ".gitignore", "Cargo.lock\n");
        if in_git {
            commit(&root);
        }
        write(&root, format!("target/own/{TOOL}"), "");
        project.collected(&["--full"]);
        let inputs = || project.baseline().inputs.into_keys().collect::<Vec<_>>();
        let expected = inputs();
        for directory in ["target/made", "target/own", "../outside"] {
            for mode in ["--full", "--diff"] {
                project.collected(&[mode, "--build-dir", directory]);
                assert_eq!(inputs(), expected, "in Git: {in_git}, {directory}");
                assert_eq!(project.json(&["select"])["tests"], json!([]));
            }
        }
        // Ripple marks only a directory that it creates.
        for (directory, marked) in [("target/made", true), ("target/own", false)] {
            let tag = root.join(directory).join("CACHEDIR.TAG");
            assert_eq!(tag.exists(), marked, "{directory}");
        }
        assert!(project.base.join("outside/CACHEDIR.TAG").exists());
    }
}
