//! Runs `cargo ripple` on disposable workspaces that compile files without the extension `rs`.

use std::collections::BTreeSet;
use std::fs;
use std::process::Command;

use serde_json::{Value as Json, json};

mod common;
use common::{git, write};
#[path = "common/project.rs"]
mod project;
use project::Project;

/// Holds code outside every function, and a function so that tests have hits in the file.
const DEFS: &str = "pub fn one() -> u8 { 1 }\npub const N: u8 = 1;\n";
const DEFS_IN_ALPHA: &str = "crates/alpha/src/defs.in";

impl Project {
    fn commit(&self) {
        let root = self.base.join("ws");
        write(&root, ".gitignore", "target/\n");
        git(&root, &["init", "-q"]);
        git(&root, &["add", "."]);
        git(&root, &["commit", "-q", "--allow-empty", "-m", "change"]);
    }

    /// Commit everything and run a command that must succeed.
    fn ripple(&self, args: &[&str]) -> Json {
        self.commit();
        let output = Command::new(env!("CARGO_BIN_EXE_cargo-ripple"))
            .arg("ripple")
            .args(args)
            .arg("--json")
            .current_dir(self.base.join("ws"))
            .env_clear()
            .envs(&self.environment)
            .output()
            .unwrap();
        assert!(
            output.status.success() || args == ["select"] && output.status.code() == Some(4),
            "{output:?}"
        );
        serde_json::from_slice(&output.stdout).unwrap()
    }

    fn collect(&self) {
        let report = self.ripple(&["collect", "--full"]);
        assert_eq!(report["gaps"], json!([]), "{report}");
    }

    fn edit(&self, path: &str, before: &str, after: &str) {
        let file = self.base.join("ws").join(path);
        let text = fs::read_to_string(&file).unwrap();
        assert_eq!(text.matches(before).count(), 1, "{before}");
        fs::write(&file, text.replace(before, after)).unwrap();
    }

    /// The names of the selected tests, or `None` for the full suite.
    fn selected(&self) -> Option<BTreeSet<String>> {
        let report = self.ripple(&["select"]);
        let name = |test: &Json| test["test"].as_str().unwrap().to_owned();
        Some(report["tests"].as_array()?.iter().map(name).collect())
    }

    /// The tests that one edit selects. The file is restored afterwards.
    fn selected_after(&self, path: &str, before: &str, after: &str) -> Option<BTreeSet<String>> {
        self.edit(path, before, after);
        let selected = self.selected();
        self.edit(path, after, before);
        selected
    }
}

fn set(names: &[&str]) -> Option<BTreeSet<String>> {
    Some(names.iter().map(|name| (*name).to_owned()).collect())
}

fn manifest(name: &str, dependencies: &str) -> String {
    format!(
        "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
         [dependencies]\n{dependencies}"
    )
}

/// One package whose library includes `defs.in` and has these tests.
fn package(tests: &str) -> Project {
    let project = Project::new();
    project.write("ws/Cargo.toml", &manifest("app", ""));
    project.write("ws/src/defs.in", DEFS);
    let library = format!("include!(\"defs.in\");\n{tests}");
    project.write("ws/src/lib.rs", &library);
    project
}

/// `beta` compiles files of `alpha` and of a directory without a package. `gamma` depends on
/// `beta`, and `delta` on nothing. The test of each package has its name.
fn workspace() -> Project {
    let project = Project::new();
    project.write(
        "ws/Cargo.toml",
        "[workspace]\nmembers = [\"crates/*\"]\nresolver = \"3\"\n\n\
         [workspace.metadata.ripple]\nversion = 1\n\n\
         [[workspace.metadata.ripple.rule]]\npaths = [\"**/ruled.*\"]\nfilterset = \"none()\"\n",
    );
    for (package, dependencies, library) in [
        (
            "alpha",
            "",
            "include!(\"defs.in\");\n\
             pub const NOTE: &str = include_str!(\"note.txt\");\n\
             #[test] fn alpha() { assert!(one() + N > 0 && !NOTE.is_empty()); }\n",
        ),
        (
            "beta",
            "",
            "mod defs { include!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/../alpha/src/defs.in\")); }\n\
             mod shared { include!(\"../../../shared/defs.in\"); }\n\
             mod ruled { include!(\"../../../shared/ruled.in\"); }\n\
             include!(\"../../../shared/constants.in\");\n\
             pub const NOTE: &[u8] = include_bytes!(\"../../alpha/src/note.txt\");\n\
             pub const RULED: &str = include_str!(\"ruled.txt\");\n\
             pub const OWN: &str = include_str!(\"own.txt\");\n\
             pub const MANIFEST: &str = include_str!(\"../../alpha/Cargo.toml\");\n\
             pub fn sum() -> u8 { defs::N + shared::N + ruled::N + CONSTANT }\n\
             #[test] fn beta() { assert!(sum() > 0 && NOTE.len() + RULED.len() > 0); }\n\
             #[test] fn calls() { assert_eq!(shared::one() + ruled::one(), 2); }\n",
        ),
        (
            "gamma",
            "beta = { path = \"../beta\" }\n",
            "#[test] fn gamma() { assert!(beta::sum() > 0); }\n",
        ),
        ("delta", "", "#[test] fn delta() {}\n"),
    ] {
        let directory = format!("ws/crates/{package}");
        let text = manifest(package, dependencies);
        project.write(&format!("{directory}/Cargo.toml"), &text);
        project.write(&format!("{directory}/src/lib.rs"), library);
    }
    project.write(&format!("ws/{DEFS_IN_ALPHA}"), DEFS);
    project.write("ws/crates/alpha/src/note.txt", "first\n");
    project.write("ws/crates/beta/src/ruled.txt", "first\n");
    project.write("ws/crates/beta/src/own.txt", "first\n");
    project.write("ws/shared/defs.in", DEFS);
    project.write("ws/shared/ruled.in", DEFS);
    project.write("ws/shared/constants.in", "pub const CONSTANT: u8 = 1;\n");
    project
}

// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies REQ-UNCERTAIN-CHANGES
#[test]
fn a_constant_in_an_included_file_selects_the_tests_that_read_it() {
    let tests = "fn n() -> u8 { N }\n\
                 #[test] fn reads() { assert_eq!(n(), 1); }\n\
                 #[test] fn calls() { assert_eq!(one(), 1); }\n";
    let project = package(tests);
    project.collect();
    let selected = project.selected_after("src/defs.in", "N: u8 = 1", "N: u8 = 2");
    assert_eq!(selected, set(&["calls", "reads"]));
}

// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies ADR-BASELINE-VALUE
#[test]
fn a_constant_in_an_included_file_selects_the_tests_of_a_thread_local_variable() {
    let tests = "thread_local! { static KEY: u8 = const { N }; }\n\
                 #[test] fn reads() { KEY.with(|key| assert_eq!(*key, 1)); }\n\
                 #[test] fn calls() { assert_eq!(one(), 1); }\n";
    let project = package(tests);
    project.collect();
    let selected = project.selected_after("src/defs.in", "N: u8 = 1", "N: u8 = 2");
    assert_eq!(selected, set(&["calls", "reads"]));
}

/// The compiler lists data like source, so both select the same packages.
// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies REQ-UNCERTAIN-CHANGES
#[test]
fn a_compiled_file_selects_every_package_that_compiles_it() {
    let project = workspace();
    project.collect();
    let every = set(&["alpha", "beta", "calls", "gamma"]);
    let of_beta = set(&["beta", "calls", "gamma"]);
    let after = |path, before, after| project.selected_after(path, before, after);

    assert_eq!(after(DEFS_IN_ALPHA, "N: u8 = 1", "N: u8 = 2"), every);
    assert_eq!(after("crates/alpha/src/note.txt", "first", "second"), every);
    let own = "crates/beta/src/own.txt";
    assert_eq!(after(own, "first", "second"), of_beta);
    // The context reads this manifest and ignores its comments.
    let manifest = "crates/alpha/Cargo.toml";
    assert_eq!(after(manifest, "[package]", "# Why.\n[package]"), every);

    // Without a package around the file, hits show that it holds code.
    assert_eq!(after("shared/defs.in", "N: u8 = 1", "N: u8 = 2"), of_beta);
    // Without hits, a program can read it too.
    assert_eq!(after("shared/constants.in", "= 1", "= 2"), None);

    // A rule explains data, but not a file with hits.
    assert_eq!(
        after("crates/beta/src/ruled.txt", "first", "second"),
        set(&[])
    );
    assert_eq!(after("shared/ruled.in", "N: u8 = 1", "N: u8 = 2"), of_beta);
}

// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies REQ-ITEM-CHANGES
#[test]
fn an_edit_to_a_rust_file_beside_an_included_file_selects_as_before() {
    let tests = "mod more;\n\
                 #[test] fn reads() { assert!(more::read() > 0); }\n\
                 #[test] fn writes() { assert!(more::write() > 0); }\n";
    let project = package(tests);
    let more = "const M: u8 = 1;\npub fn read() -> u8 { M }\npub fn write() -> u8 { 2 }\n";
    project.write("ws/src/more.rs", more);
    project.collect();
    let after = |before, after| project.selected_after("src/more.rs", before, after);
    assert_eq!(after("{ 2 }", "{ 3 }"), set(&["writes"]));
    assert_eq!(after("M: u8 = 1", "M: u8 = 4"), set(&["reads", "writes"]));
    assert_eq!(after("const M", "// Why.\nconst M"), set(&[]));
}

// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies ADR-BASELINE-VALUE
#[test]
fn a_refresh_keeps_which_packages_compile_a_file() {
    let project = workspace();
    project.collect();
    project.edit(DEFS_IN_ALPHA, "N: u8 = 1", "N: u8 = 2");
    let report = project.ripple(&["collect", "--diff"]);
    assert_eq!(
        (&report["ran"], &report["retained"]),
        (&json!(4), &json!(1))
    );
    assert_eq!(project.selected(), set(&[]));

    let selected = project.selected_after("shared/defs.in", "{ 1 }", "{ 1 + 0 }");
    assert_eq!(selected, set(&["beta", "calls", "gamma"]));
    let library = "crates/beta/src/lib.rs";
    let selected = project.selected_after(library, "shared::N + ruled::N", "ruled::N + shared::N");
    assert_eq!(selected, set(&["beta", "gamma"]));
    let selected = project.selected_after(DEFS_IN_ALPHA, "N: u8 = 2", "N: u8 = 3");
    assert_eq!(selected, set(&["alpha", "beta", "calls", "gamma"]));
}
