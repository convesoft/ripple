//! Runs `cargo ripple` on disposable workspaces whose code comes partly from macros of the standard
//! library. The compiler places such code in a file of the toolchain.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::{PermissionsExt as _, symlink};
use std::path::PathBuf;
use std::process::Command;

use serde_json::{Value as Json, json};

mod common;
use common::{git, write};
#[path = "common/project.rs"]
mod project;
use project::Project;

const TESTS: &str = "\
#[cfg(test)]
mod tests {
    thread_local! { static X: std::cell::Cell<u8> = const { std::cell::Cell::new(1) }; }
    thread_local! { static Y: std::cell::Cell<u8> = std::cell::Cell::new(1); }
    #[test] fn constant() { assert!(X.get() > 0); }
    #[test] fn lazy() { assert!(Y.get() > 0); }
    #[test] fn plain() {}
}
";

const SLOTS: &str = "\
use std::cell::Cell;
thread_local! { pub static CONSTANT: Cell<u8> = const { Cell::new(1) }; }
thread_local! { pub static LAZY: Cell<u8> = Cell::new(2); }
";

impl Project {
    fn set(&mut self, name: &str, value: impl Into<OsString>) {
        self.environment.insert(name.into(), value.into());
    }

    fn commit(&self) {
        let root = self.base.join("ws");
        write(&root, ".gitignore", "target/\n");
        git(&root, &["init", "-q"]);
        git(&root, &["add", "."]);
        git(&root, &["commit", "-q", "--allow-empty", "-m", "change"]);
    }

    fn ripple(&self, args: &[&str]) -> Json {
        let output = Command::new(env!("CARGO_BIN_EXE_cargo-ripple"))
            .arg("ripple")
            .args(args)
            .current_dir(self.base.join("ws"))
            .env_clear()
            .envs(&self.environment)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        serde_json::from_slice(&output.stdout).unwrap()
    }

    /// Collect in a new commit. Returns each test with a gap.
    fn collect(&self) -> BTreeMap<String, Json> {
        self.collect_with(&[])
    }

    /// The same, with options for nextest.
    fn collect_with(&self, options: &[&str]) -> BTreeMap<String, Json> {
        self.commit();
        let report = self.ripple(&[&["collect", "--full", "--json"], options].concat());
        let gaps = report["gaps"].as_array().unwrap().iter();
        gaps.map(|gap| (name(gap), gap["gaps"].clone())).collect()
    }

    fn script(&self, path: &str, text: &str) -> PathBuf {
        self.write(path, &format!("#!/bin/sh\n{text}\n"));
        let file = self.base.join(path);
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
        file
    }

    /// Write `<directory>/bin/rustc`, which runs the real compiler with the sysroot at `sysroot`.
    /// Both directories look like a toolchain, and rustup accepts the path of one.
    fn sysroot(&self, directory: &str) -> PathBuf {
        let (host, real) = (field("host"), rustc("--print=sysroot"));
        let sysroot = self.base.join("sysroot");
        let libraries = self.base.join(directory).join("lib/rustlib");
        fs::create_dir_all(&libraries).unwrap();
        let real = PathBuf::from(real.trim());
        symlink(real.join("lib/rustlib").join(&host), libraries.join(&host)).unwrap();
        let (real, sysroot) = (real.display(), sysroot.display());
        let text = format!("exec '{real}/bin/rustc' --sysroot '{sysroot}' \"$@\"");
        self.script(&format!("{directory}/bin/rustc"), &text)
    }

    /// What the compiler wrapper noted about each crate.
    fn records(&self) -> BTreeSet<PathBuf> {
        let mut records = BTreeSet::new();
        let mut pending = vec![self.base.join("ws/target/ripple")];
        while let Some(directory) = pending.pop() {
            for entry in fs::read_dir(directory).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    pending.push(path);
                } else if path.extension().is_some_and(|end| end == "ripple-unit") {
                    records.insert(path);
                }
            }
        }
        records
    }

    fn selected(&self) -> BTreeSet<String> {
        let report = self.ripple(&["select", "--json"]);
        let Some(tests) = report["tests"].as_array() else {
            panic!("{report}")
        };
        tests.iter().map(name).collect()
    }

    /// The tests that one edit selects. The file is restored afterwards.
    fn selected_after(&self, path: &str, before: &str, after: &str) -> BTreeSet<String> {
        let file = self.base.join(path);
        let original = fs::read_to_string(&file).unwrap();
        assert_eq!(original.matches(before).count(), 1, "{before}");
        fs::write(&file, original.replace(before, after)).unwrap();
        let selected = self.selected();
        fs::write(&file, original).unwrap();
        selected
    }
}

fn field(name: &str) -> String {
    let version = rustc("-vV");
    let mut lines = version.lines();
    let value = lines.find_map(|line| line.strip_prefix(name)?.strip_prefix(": "));
    value.unwrap().to_owned()
}

fn name(test: &Json) -> String {
    test["test"].as_str().unwrap().to_owned()
}

fn set(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

fn manifest(name: &str, rest: &str) -> String {
    format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n{rest}")
}

/// One package. `constant` and `lazy` each use a thread-local variable.
fn package() -> Project {
    let project = Project::new();
    project.write("ws/Cargo.toml", &manifest("app", ""));
    project.write("ws/src/lib.rs", TESTS);
    project
}

fn rustc(argument: &str) -> String {
    let output = Command::new("rustc").arg(argument).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

// @mara verifies ADR-BASELINE-VALUE
// @mara verifies REQ-PROFILE-RECOVERY
#[test]
fn thread_local_variables_leave_no_gap() {
    let project = package();
    assert_eq!(project.collect(), BTreeMap::new());
    assert_eq!(project.selected(), set(&[]));
}

/// With `rust-src`, the compiler names the installed files instead of `/rustc/<commit>`. It looks
/// only for `library/std/src/lib.rs`.
// @mara verifies ADR-BASELINE-VALUE
#[test]
fn thread_local_variables_leave_no_gap_with_installed_sources() {
    let mut project = package();
    let sysroot = project.base.join("sysroot");
    project.write("sysroot/lib/rustlib/src/rust/library/std/src/lib.rs", "");
    project.sysroot("sysroot");
    project.set("RUSTUP_TOOLCHAIN", &sysroot);

    assert_eq!(project.collect(), BTreeMap::new());
    assert_eq!(project.selected(), set(&[]));

    // The same sources inside the workspace could change with it.
    let inside = project.base.join("ws/target/library");
    let installed = sysroot.join("lib/rustlib/src/rust/library");
    fs::rename(&installed, &inside).unwrap();
    symlink(&inside, &installed).unwrap();
    let gaps = project.collect();
    assert_eq!(
        gaps.keys().cloned().collect::<BTreeSet<_>>(),
        set(&["tests::constant", "tests::lazy"])
    );
}

/// Without its commit, nothing shows that the compiler belongs to these sources.
// @mara verifies ADR-BASELINE-VALUE
#[test]
fn installed_sources_of_a_compiler_without_a_commit_keep_the_gap() {
    let mut project = package();
    project.write("sysroot/lib/rustlib/src/rust/library/std/src/lib.rs", "");
    let compiler = project.sysroot("sysroot");
    project.set("RUSTUP_TOOLCHAIN", project.base.join("sysroot"));
    let script = fs::read_to_string(&compiler).unwrap();
    let version = rustc("-vV").replace(&field("commit-hash"), "unknown");
    let answer = format!("#!/bin/sh\nif [ \"$*\" = -vV ]; then echo '{version}'; exit; fi\n");
    fs::write(&compiler, script.replace("#!/bin/sh\n", &answer)).unwrap();
    let gaps = project.collect();
    assert_eq!(
        gaps.into_keys().collect::<BTreeSet<_>>(),
        set(&["tests::constant", "tests::lazy"])
    );
}

/// No hit names the declaration, so the change itself must reach the tests.
// @mara verifies ADR-BASELINE-VALUE
// @mara verifies ADR-CHANGE-EFFECTS
#[test]
fn an_edited_thread_local_variable_selects_the_tests_that_use_it() {
    let project = Project::new();
    project.write(
        "ws/Cargo.toml",
        "[workspace]\nresolver = \"3\"\nmembers = [\"app\", \"checks\", \"tool\"]\n",
    );
    project.write("ws/tool/Cargo.toml", &manifest("tool", ""));
    project.write("ws/tool/src/slot.rs", SLOTS);
    project.write("ws/tool/src/lib.rs", "pub mod slot;\n");
    project.write(
        "ws/tool/src/main.rs",
        "mod slot;\nfn main() { assert!(slot::CONSTANT.get() + slot::LAZY.get() > 0); }\n",
    );
    // Cargo builds a program only for the integration tests of its package.
    project.write("ws/tool/tests/none.rs", "");
    let dependency = "[dependencies]\ntool = { path = \"../tool\" }\n";
    project.write("ws/app/Cargo.toml", &manifest("app", dependency));
    project.write(
        "ws/app/src/lib.rs",
        "#[test] fn reads() { assert!(tool::slot::CONSTANT.get() > 0); }\n\
         #[test] fn local() {\n\
             thread_local! { static INNER: u8 = const { 7 }; }\n\
             INNER.with(|value| assert!(*value > 0));\n\
         }\n",
    );
    // This package does not depend on the program that its test starts.
    project.write("ws/checks/Cargo.toml", &manifest("checks", ""));
    project.write(
        "ws/checks/src/lib.rs",
        "#[test] fn starts() {\n\
             let test = std::env::current_exe().unwrap();\n\
             let mut programs = test.ancestors().map(|dir| dir.join(\"target/debug/tool\"));\n\
             let program = programs.find(|program| program.is_file()).unwrap();\n\
             assert!(std::process::Command::new(program).status().unwrap().success());\n\
         }\n\
         #[test] fn idles() {}\n",
    );
    // No edit to the variables of that program would select the test, so its gap stays.
    let unresolved = json!(["unresolved-source"]);
    let expected = BTreeMap::from([("starts".to_owned(), unresolved)]);
    assert_eq!(project.collect(), expected);
    assert_eq!(project.selected(), set(&["starts"]));

    let slot = "ws/tool/src/slot.rs";
    for (before, after) in [
        ("Cell::new(1)", "Cell::new(3)"),
        ("Cell::new(2)", "Cell::new(4)"),
    ] {
        let selected = project.selected_after(slot, before, after);
        assert_eq!(selected, set(&["local", "reads", "starts"]), "{before}");
    }
    let selected = project.selected_after("ws/app/src/lib.rs", "{ 7 }", "{ 8 }");
    assert!(selected.contains("local"), "{selected:?}");
}

/// Only the exact directory of the active toolchain counts as the standard library.
// @mara verifies ADR-BASELINE-VALUE
// @mara verifies REQ-PROFILE-RECOVERY
#[test]
fn a_path_that_resembles_the_standard_library_keeps_its_gap() {
    let commit = field("commit-hash");
    let other = "0".repeat(40);
    let mut project = package();
    let source = project.base.join("ws");
    for destination in [
        format!("/rustc/{other}/library/std"),
        format!("/rustc/{commit}/compiler/std"),
        format!("/rustc/{commit}/library-copy/std"),
        format!("/rustc/{commit}/library/../std"),
        format!("/copy/rustc/{commit}/library/std"),
    ] {
        let remap = format!("--remap-path-prefix={}={destination}", source.display());
        project.set("CARGO_ENCODED_RUSTFLAGS", remap);
        let gaps = project.collect();
        let gap = json!(["unresolved-source"]);
        assert_eq!(gaps.get("tests::plain"), Some(&gap), "{destination}");
    }
}

// @mara verifies ADR-BASELINE-VALUE
// @mara verifies REQ-PROFILE-RECOVERY
#[test]
fn generated_code_and_code_outside_the_root_keep_their_gaps() {
    let project = Project::new();
    project.write("ws/Cargo.toml", &manifest("app", ""));
    project.write(
        "ws/build.rs",
        "fn main() {\n\
             let file = std::env::var(\"OUT_DIR\").unwrap() + \"/made.rs\";\n\
             std::fs::write(file, \"pub fn made() -> u8 { 1 }\").unwrap();\n\
         }\n",
    );
    project.write(
        "ws/src/lib.rs",
        "include!(concat!(env!(\"OUT_DIR\"), \"/made.rs\"));\n\
         #[test] fn generated() { assert_eq!(made(), 1); }\n\
         #[test] fn plain() {}\n",
    );
    let unresolved = json!(["unresolved-source"]);
    let expected = BTreeMap::from([("generated".to_owned(), unresolved.clone())]);
    assert_eq!(project.collect(), expected);

    // Nothing notices an edit to this variable, and its hits lie in the standard library.
    let project = Project::new();
    project.write("near/Cargo.toml", &manifest("near", ""));
    project.write("near/src/lib.rs", SLOTS);
    let dependency = "[dependencies]\nnear = { path = \"../near\" }\n";
    project.write("ws/Cargo.toml", &manifest("app", dependency));
    project.write(
        "ws/src/lib.rs",
        "#[test] fn reads() { assert!(near::CONSTANT.get() > 0); }\n\
         #[test] fn plain() {}\n",
    );
    let expected = BTreeMap::from([("reads".to_owned(), unresolved)]);
    assert_eq!(project.collect(), expected);
}

/// An initializer can call a function that reports its caller.
// @mara verifies REQ-UNCERTAIN-CHANGES
// @mara verifies ADR-ITEM-HASHES
#[test]
fn a_moved_thread_local_variable_selects_the_tests_that_use_it() {
    let project = Project::new();
    project.write("ws/Cargo.toml", &manifest("app", ""));
    project.write(
        "ws/src/lib.rs",
        "#[track_caller] const fn here() -> u32 { std::panic::Location::caller().line() }\n\n\
         thread_local! { static X: u32 = const { here() }; }\n\
         #[test] fn outer() { X.with(|v| assert_eq!(*v, 3)); }\n\
         #[test] fn inner() {\n\
             thread_local! { static Y: u32 = const { here() }; }\n\
             Y.with(|v| assert_eq!(*v, 6));\n\
         }\n",
    );
    assert_eq!(project.collect(), BTreeMap::new());
    assert_eq!(project.selected(), set(&[]));
    let selected = project.selected_after(
        "ws/src/lib.rs",
        "thread_local! { static X",
        "\nthread_local! { static X",
    );
    assert_eq!(selected, set(&["inner", "outer"]));
    let selected = project.selected_after(
        "ws/src/lib.rs",
        "thread_local! { static Y",
        "\nthread_local! { static Y",
    );
    assert!(selected.contains("inner"), "{selected:?}");
}

/// A failed attempt can leave the output of a program for the next one.
// @mara verifies ADR-BASELINE-VALUE
#[test]
fn a_program_of_another_package_in_one_attempt_keeps_the_gap_of_the_test() {
    let project = Project::new();
    project.write(
        "ws/Cargo.toml",
        "[workspace]\nresolver = \"3\"\nmembers = [\"checks\", \"tool\"]\n",
    );
    project.write("ws/tool/Cargo.toml", &manifest("tool", ""));
    project.write(
        "ws/tool/src/main.rs",
        "const VALUE: u8 = 1;\nfn main() { print!(\"{VALUE}\"); }\n",
    );
    project.write("ws/tool/tests/none.rs", "");
    project.write("ws/checks/Cargo.toml", &manifest("checks", ""));
    project.write(
        "ws/checks/src/lib.rs",
        "thread_local! { static EXPECTED: u8 = const { b'1' }; }\n\
         #[test] fn retried() {\n\
             let saved = std::path::PathBuf::from(std::env::var(\"SCRATCH\").unwrap()).join(\"saved\");\n\
             if let Ok(output) = std::fs::read(&saved) {\n\
                 return EXPECTED.with(|expected| assert_eq!(output, [*expected]));\n\
             }\n\
             let test = std::env::current_exe().unwrap();\n\
             let mut programs = test.ancestors().map(|dir| dir.join(\"target/debug/tool\"));\n\
             let program = programs.find(|program| program.is_file()).unwrap();\n\
             let output = std::process::Command::new(program).output().unwrap().stdout;\n\
             std::fs::write(saved, output).unwrap();\n\
             panic!(\"retry\");\n\
         }\n",
    );
    let unresolved = json!(["unresolved-source"]);
    let expected = BTreeMap::from([("retried".to_owned(), unresolved)]);
    assert_eq!(project.collect_with(&["--", "--retries", "1"]), expected);
    let selected = project.selected_after("ws/tool/src/main.rs", "u8 = 1", "u8 = 2");
    assert_eq!(selected, set(&["retried"]));
}

/// The compiler can then name any file of the user as one of the standard library.
// @mara verifies ADR-BASELINE-VALUE
// @mara verifies REQ-PROFILE-RECOVERY
#[test]
fn code_renamed_to_the_standard_library_keeps_its_gap() {
    let project = || {
        let project = Project::new();
        project.write(
            "ws/Cargo.toml",
            "[workspace]\nresolver = \"3\"\nmembers = [\"app\", \"one\"]\n",
        );
        project.write("ws/one/Cargo.toml", &manifest("one", ""));
        project.write("ws/one/src/lib.rs", "pub fn value() -> u8 { 1 }\n");
        let dependency = "[dependencies]\none = { path = \"../one\" }\n";
        project.write("ws/app/Cargo.toml", &manifest("app", dependency));
        project.write(
            "ws/app/src/lib.rs",
            "#[test] fn reads() { assert_eq!(one::value(), 1); }\n",
        );
        project
    };
    let library = format!("/rustc/{}/library/std", field("commit-hash"));
    let flag = |project: &Project| {
        let one = project.base.join("ws/one");
        format!("--remap-path-prefix={}={library}", one.display())
    };
    let check = |project: &Project| {
        let gaps = project.collect();
        assert_eq!(gaps.get("reads"), Some(&json!(["unresolved-source"])));
        let selected = project.selected_after("ws/one/src/lib.rs", "{ 1 }", "{ 2 }");
        assert_eq!(selected, set(&["reads"]));
    };

    let mut by_variable = project();
    by_variable.set("CARGO_ENCODED_RUSTFLAGS", flag(&by_variable));
    check(&by_variable);
    // Cargo reuses the build, so no compiler runs.
    check(&by_variable);

    let by_configuration = project();
    let settings = format!(
        "[target.'cfg(all())']\nrustflags = [{:?}]\n",
        flag(&by_configuration)
    );
    by_configuration.write("ws/.cargo/config.toml", &settings);
    check(&by_configuration);

    // Nothing shows what a wrapper adds.
    let mut by_wrapper = project();
    let text = format!("exec \"$@\" '{}'", flag(&by_wrapper));
    let wrapper = by_wrapper.script("wrapper", &text);
    by_wrapper.set("RUSTC_WORKSPACE_WRAPPER", wrapper);
    check(&by_wrapper);
}

/// An edit selects the package whose directory holds the file, which can be another one than the
/// package that compiles it.
// @mara verifies ADR-BASELINE-VALUE
// @mara verifies ADR-CHANGE-EFFECTS
#[test]
fn a_file_compiled_by_the_package_around_its_own_keeps_the_gap() {
    let project = Project::new();
    let members = "[workspace]\nmembers = [\"src/keys\"]\n";
    project.write("ws/Cargo.toml", &manifest("app", members));
    project.write(
        "ws/src/lib.rs",
        "mod keys;\n#[test] fn reads() { keys::KEY.with(|key| assert_eq!(*key, 1)); }\n",
    );
    project.write(
        "ws/src/keys/Cargo.toml",
        &manifest("keys", "[lib]\npath = \"mod.rs\"\n"),
    );
    project.write(
        "ws/src/keys/mod.rs",
        "thread_local! { pub static KEY: u8 = const { 1 }; }\n",
    );
    let unresolved = json!(["unresolved-source"]);
    let expected = BTreeMap::from([("reads".to_owned(), unresolved)]);
    assert_eq!(project.collect(), expected);
    let selected = project.selected_after("ws/src/keys/mod.rs", "{ 1 }", "{ 2 }");
    assert_eq!(selected, set(&["reads"]));
}

// @mara verifies ADR-BASELINE-VALUE
#[test]
fn a_dependency_in_the_output_directory_keeps_the_gap() {
    let project = Project::new();
    let dependency = "[dependencies]\ndep = { path = \"../out/dep\" }\n";
    project.write("ws/Cargo.toml", &manifest("app", dependency));
    project.write(
        "ws/src/lib.rs",
        "#[test] fn reads() { assert_eq!(dep::CONSTANT.get(), 1); }\n",
    );
    let settings = "[build]\ntarget-dir = \"../out\"\n";
    project.write("ws/.cargo/config.toml", settings);
    project.write("out/dep/Cargo.toml", &manifest("dep", ""));
    project.write("out/dep/src/lib.rs", SLOTS);
    let unresolved = json!(["unresolved-source"]);
    let expected = BTreeMap::from([("reads".to_owned(), unresolved)]);
    assert_eq!(project.collect(), expected);
    let slot = "out/dep/src/lib.rs";
    let selected = project.selected_after(slot, "Cell::new(1)", "Cell::new(3)");
    assert_eq!(selected, set(&["reads"]));
}

/// Git ignores the file, so no baseline knows its content.
// @mara verifies ADR-BASELINE-VALUE
#[test]
fn a_source_that_is_no_input_keeps_the_gap() {
    let project = Project::new();
    project.write("ws/Cargo.toml", &manifest("app", ""));
    project.write("ws/src/.gitignore", "slot.rs\n");
    project.write("ws/src/slot.rs", SLOTS);
    project.write(
        "ws/src/lib.rs",
        "mod slot;\n#[test] fn reads() { assert_eq!(slot::CONSTANT.get(), 1); }\n",
    );
    let unresolved = json!(["unresolved-source"]);
    let expected = BTreeMap::from([("reads".to_owned(), unresolved)]);
    assert_eq!(project.collect(), expected);
}

/// A rule can keep an edit to such a file from selecting its package, unless a hit names the file.
// @mara verifies ADR-BASELINE-VALUE
#[test]
fn code_in_a_file_with_another_extension_keeps_the_gap() {
    let project = package();
    project.write("ws/src/note.txt", "No code, only a note!\n");
    project.write(
        "ws/src/lib.rs",
        &format!("pub const NOTE: &str = include_str!(\"note.txt\");\n{TESTS}"),
    );
    assert_eq!(project.collect(), BTreeMap::new());

    project.write(
        "ws/src/slot.in",
        &format!("pub fn one() -> u8 {{ 1 }}\n{SLOTS}"),
    );
    project.write(
        "ws/src/lib.rs",
        "include!(\"slot.in\");\n\
         #[test] fn calls() { assert_eq!(one(), 1); }\n\
         #[test] fn reads() { assert_eq!(CONSTANT.get(), 1); }\n",
    );
    let unresolved = json!(["unresolved-source"]);
    let expected = BTreeMap::from([("reads".to_owned(), unresolved)]);
    assert_eq!(project.collect(), expected);
    let selected = project.selected_after("ws/src/slot.in", "Cell::new(1)", "Cell::new(3)");
    assert_eq!(selected, set(&["calls", "reads"]));
}

/// A sysroot need not hold the compiler that the build uses.
// @mara verifies ADR-BASELINE-VALUE
// @mara verifies REQ-PROFILE-RECOVERY
#[test]
fn an_unusable_compiler_in_the_sysroot_keeps_the_gap() {
    let mut project = package();
    project.sysroot("compiler");
    let inner = project.sysroot("sysroot");
    project.set("RUSTUP_TOOLCHAIN", project.base.join("compiler"));
    // The other two cases differ from this one only in the program that Ripple asks.
    assert_eq!(project.collect(), BTreeMap::new());

    let failing = format!("echo 'commit-hash: {}'\nexit 1", field("commit-hash"));
    project.script("sysroot/bin/rustc", &failing);
    let expected = set(&["tests::constant", "tests::lazy"]);
    let gaps = project.collect();
    assert_eq!(gaps.into_keys().collect::<BTreeSet<_>>(), expected);

    fs::set_permissions(&inner, fs::Permissions::from_mode(0o644)).unwrap();
    let gaps = project.collect();
    assert_eq!(gaps.into_keys().collect::<BTreeSet<_>>(), expected);
}

/// The setting can name a script that adds flags, even in a directory that looks like a toolchain.
// @mara verifies ADR-BASELINE-VALUE
#[test]
fn a_compiler_that_the_user_names_keeps_the_gap() {
    let compiler = rustc("--print=sysroot").trim().to_owned() + "/bin/rustc";
    let expected = set(&["tests::constant", "tests::lazy"]);
    for variable in ["RUSTC", "CARGO_BUILD_RUSTC"] {
        let mut project = package();
        project.set(variable, &compiler);
        let gaps = project.collect();
        assert_eq!(
            gaps.into_keys().collect::<BTreeSet<_>>(),
            expected,
            "{variable}"
        );
    }
    let project = package();
    let settings = format!("[build]\nrustc = {compiler:?}\n");
    project.write("ws/.cargo/config.toml", &settings);
    let gaps = project.collect();
    assert_eq!(gaps.into_keys().collect::<BTreeSet<_>>(), expected);
}

/// A cache can restore the outputs of Cargo without the record beside them. The record of an older
/// build of the same crate says nothing about them.
// @mara verifies ADR-BASELINE-VALUE
#[test]
fn a_crate_without_its_own_record_keeps_the_gap() {
    let mut project = package();
    assert_eq!(project.collect(), BTreeMap::new());
    let before = project.records();
    project.set("CARGO_PROFILE_DEV_OPT_LEVEL", "1");
    assert_eq!(project.collect(), BTreeMap::new());
    let records = project.records();
    let added: Vec<_> = records.difference(&before).collect();
    assert!(!before.is_empty() && !added.is_empty(), "{records:?}");
    for record in added {
        fs::remove_file(record).unwrap();
    }
    let gaps = project.collect();
    assert_eq!(
        gaps.into_keys().collect::<BTreeSet<_>>(),
        set(&["tests::constant", "tests::lazy"])
    );
}

/// rustc escapes only the plain space in the names of a crate's sources.
// @mara verifies ADR-BASELINE-VALUE
#[test]
fn a_source_with_an_unusual_space_in_its_name_is_found() {
    let project = Project::new();
    project.write("ws/Cargo.toml", &manifest("app", ""));
    let read = "#[test] fn reads() { assert_eq!(slot::CONSTANT.get(), 1); }\n";
    let names = ["slot\u{2003}x.rs", "slot x.rs"];
    for name in names {
        project.write(&format!("ws/src/{name}"), SLOTS);
        let source = format!("#[path = \"{name}\"] mod slot;\n{read}");
        project.write("ws/src/lib.rs", &source);
        assert_eq!(project.collect(), BTreeMap::new(), "{name:?}");
    }
    // Git ignores the file, so no baseline knows its content.
    for name in names {
        let project = Project::new();
        project.write("ws/Cargo.toml", &manifest("app", ""));
        project.write("ws/src/.gitignore", "slot*\n");
        project.write(&format!("ws/src/{name}"), SLOTS);
        let source = format!("#[path = \"{name}\"] mod slot;\n{read}");
        project.write("ws/src/lib.rs", &source);
        let gaps = project.collect();
        let expected = BTreeMap::from([("reads".to_owned(), json!(["unresolved-source"]))]);
        assert_eq!(gaps, expected, "{name:?}");
    }
}

/// Ripple trusts some macros by name not to observe their position. `thread_local!` can take such
/// a name, also for the other files of the crate.
// @mara verifies ADR-BASELINE-VALUE
// @mara verifies REQ-UNCERTAIN-CHANGES
#[test]
fn a_thread_local_variable_behind_a_trusted_macro_name_keeps_the_gap() {
    let slot = "#[track_caller] const fn here() -> u32 { std::panic::Location::caller().line() }\n\
        format! { static X: u32 = const { here() }; }\n\
        #[test] fn reads() { X.with(|v| assert_eq!(*v, LINE)); }\n";
    let alias = "use std::thread_local as format;\n";
    let wrapper = "macro_rules! format { ($($t:tt)*) => { thread_local! { $($t)* } } }\n";
    let child = "#[path = \"slot.rs\"] mod slot;\n";
    for (root, file, line) in [
        (format!("{alias}{slot}"), String::new(), "3"),
        (
            format!("{alias}{child}"),
            format!("use super::format;\n{slot}"),
            "3",
        ),
        (format!("{wrapper}{child}"), slot.to_owned(), "2"),
    ] {
        let project = Project::new();
        project.write("ws/Cargo.toml", &manifest("app", ""));
        project.write("ws/src/lib.rs", &root.replace("LINE", line));
        project.write("ws/src/slot.rs", &file.replace("LINE", line));
        let gaps = project.collect();
        let tests: Vec<_> = gaps.values().collect();
        assert_eq!(tests, [&json!(["unresolved-source"])], "{root}");
        let edited = if file.is_empty() { "lib" } else { "slot" };
        let selected =
            project.selected_after(&format!("ws/src/{edited}.rs"), "format! {", "\nformat! {");
        assert_eq!(selected, gaps.into_keys().collect(), "{root}");
    }
}
