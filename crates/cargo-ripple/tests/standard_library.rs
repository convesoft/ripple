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
        self.commit();
        let report = self.ripple(&["collect", "--full", "--json"]);
        let gaps = report["gaps"].as_array().unwrap().iter();
        gaps.map(|gap| (name(gap), gap["gaps"].clone())).collect()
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
    let version = rustc("-vV");
    let host = version
        .lines()
        .find_map(|line| line.strip_prefix("host: "))
        .unwrap();
    let real = PathBuf::from(rustc("--print=sysroot").trim());
    let sysroot = project.base.join("sysroot");
    project.write("sysroot/lib/rustlib/src/rust/library/std/src/lib.rs", "");
    symlink(
        real.join("lib/rustlib").join(host),
        sysroot.join("lib/rustlib").join(host),
    )
    .unwrap();
    let script = format!(
        "#!/bin/sh\nexec '{}/bin/rustc' --sysroot '{}' \"$@\"\n",
        real.display(),
        sysroot.display()
    );
    project.write("sysroot/bin/rustc", &script);
    let compiler = sysroot.join("bin/rustc");
    fs::set_permissions(&compiler, fs::Permissions::from_mode(0o755)).unwrap();
    project.set("RUSTC", compiler);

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
    let version = rustc("-vV");
    let commit = version
        .lines()
        .find_map(|line| line.strip_prefix("commit-hash: "))
        .unwrap();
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
