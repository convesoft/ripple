//! Runs `cargo ripple` on disposable workspaces that compile Rust files through symbolic links.

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::symlink;
use std::process::Command;

use serde_json::{Value as Json, json};

mod common;
use common::{git, write};
#[path = "common/project.rs"]
mod project;
use project::Project;

const ONE: &str = "pub fn f() -> u8 { 1 }\npub fn g() -> u8 { 1 }\n";
const TWO: &str = "pub fn f() -> u8 { 2 }\npub fn g() -> u8 { 1 }\n";
const TESTS: &str = "#[test] fn calls_f() { assert!(a::f() > 0); }\n\
                     #[test] fn calls_g() { assert!(a::g() > 0); }\n";

impl Project {
    /// Commit everything and run a command that must succeed.
    fn ripple(&self, args: &[&str]) -> Json {
        let root = self.base.join("ws");
        write(&root, ".gitignore", "target/\n");
        git(&root, &["init", "-q"]);
        git(&root, &["add", "."]);
        git(&root, &["commit", "-q", "--allow-empty", "-m", "change"]);
        let output = Command::new(env!("CARGO_BIN_EXE_cargo-ripple"))
            .args(["ripple", args[0], "--json"])
            .args(&args[1..])
            .current_dir(root)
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

    fn link(&self, target: &str, path: &str) {
        let link = self.base.join("ws").join(path);
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        drop(fs::remove_file(&link));
        symlink(target, link).unwrap();
    }

    /// The names of the selected tests, or `None` for the full suite.
    fn selected(&self) -> Option<BTreeSet<String>> {
        let report = self.ripple(&["select"]);
        let name = |test: &Json| test["test"].as_str().unwrap().to_owned();
        Some(report["tests"].as_array()?.iter().map(name).collect())
    }

    /// A package at `directory`, which is empty for the root.
    fn package(&self, directory: &str, name: &str, dependencies: &str, library: &str) {
        let manifest = format!(
            "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
             [dependencies]\n{dependencies}"
        );
        self.write(&format!("ws/{directory}/Cargo.toml"), &manifest);
        self.write(&format!("ws/{directory}/src/lib.rs"), library);
    }
}

fn set(names: &[&str]) -> Option<BTreeSet<String>> {
    Some(names.iter().map(|name| (*name).to_owned()).collect())
}

/// `alpha` holds the files and the link `shared.rs`. `beta` and `gamma` compile through it, `delta`
/// depends on `gamma`, and `runner` starts the program of `beta`. The other tests have the name of
/// their package.
fn workspace() -> Project {
    let project = Project::new();
    project.write(
        "ws/Cargo.toml",
        "[workspace]\nmembers = [\"crates/*\"]\nresolver = \"3\"\n",
    );
    let shared = "#[path = \"../../alpha/shared.rs\"]\npub mod a;\n";
    project.package("crates/alpha", "alpha", "", "#[test] fn alpha() {}\n");
    let beta = format!("{shared}#[test] fn beta() {{ assert!(a::f() > 0); }}\n");
    project.package("crates/beta", "beta", "", &beta);
    project.write(
        "ws/crates/beta/src/main.rs",
        "fn main() { assert!(beta::a::f() > 0); }\n",
    );
    // Cargo builds the program only for an integration test.
    project.write("ws/crates/beta/tests/empty.rs", "");
    let gamma = format!("{shared}#[test] fn gamma() {{}}\n");
    project.package("crates/gamma", "gamma", "", &gamma);
    let delta = "#[test] fn delta() { assert!(gamma::a::f() > 0); }\n";
    let on_gamma = "gamma = { path = \"../gamma\" }\n";
    project.package("crates/delta", "delta", on_gamma, delta);
    let runner = "#[test] fn runner() {\n\
                  let test = std::env::current_exe().unwrap();\n\
                  let mut places = test.ancestors().map(|dir| dir.join(\"target/debug/beta\"));\n\
                  let program = places.find(|place| place.is_file()).unwrap();\n\
                  assert!(std::process::Command::new(program).status().unwrap().success());\n}\n\
                  #[test] fn unrelated() {}\n";
    project.package("crates/runner", "runner", "", runner);
    project.write("ws/crates/alpha/one.rs", ONE);
    project.write("ws/crates/alpha/two.rs", TWO);
    project.link("one.rs", "crates/alpha/shared.rs");
    project
}

// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies REQ-UNCERTAIN-CHANGES
#[test]
fn a_link_that_leads_to_another_rust_file_selects_the_tests_that_ran_code_through_it() {
    let project = Project::new();
    project.package(
        "",
        "app",
        "",
        "mod a;\n#[test] fn calls_a() { assert_eq!(a::f(), 1); }\n",
    );
    project.write("ws/src/one.rs", "pub fn f() -> u8 { 1 }\n");
    project.link("one.rs", "src/a.rs");
    let write_second = || project.write("ws/src/two.rs", "pub fn f() -> u8 { 1 + 0 }\n");
    write_second();
    project.collect();
    assert_eq!(project.selected(), set(&[]));

    project.link("two.rs", "src/a.rs");
    assert_eq!(project.selected(), set(&["calls_a"]));
    // Cargo builds again only if a file is newer than the last build.
    write_second();
    let report = project.ripple(&["collect", "--diff"]);
    assert_eq!(
        (&report["ran"], &report["retained"]),
        (&json!(1), &json!(0))
    );
    assert_eq!(project.selected(), set(&[]));

    // The refresh recorded the new file.
    project.write("ws/src/two.rs", "pub fn f() -> u8 { 2 }\n");
    assert_eq!(project.selected(), set(&["calls_a"]));
}

// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies REQ-UNCERTAIN-CHANGES
#[test]
fn a_link_at_any_place_on_the_way_to_a_rust_file_selects_its_package() {
    let project = Project::new();
    let library = format!(
        "mod a;\nmod chain;\n#[path = \"gen/inner.rs\"] mod inner;\n\
         #[path = \"odd.rs/inner.rs\"] mod odd;\n{TESTS}\
         #[test] fn others() {{ assert!(chain::f() + inner::f() + odd::f() > 0); }}\n"
    );
    project.package("", "app", "", &library);
    project.write("ws/src/one.rs", ONE);
    project.write("ws/src/two.rs", TWO);
    // The content alone does not show where a link leads.
    project.write("ws/src/copy.rs", ONE);
    project.write("ws/variants/a/inner.rs", ONE);
    project.write("ws/variants/b/inner.rs", TWO);
    project.link("one.rs", "src/a.rs");
    project.link("middle.rs", "src/chain.rs");
    project.link("one.rs", "src/middle.rs");
    project.link("../variants/a", "src/gen");
    project.link("../variants/a", "src/odd.rs");
    project.collect();

    for (link, before, after) in [
        ("src/a.rs", "one.rs", "two.rs"),
        ("src/a.rs", "one.rs", "copy.rs"),
        ("src/chain.rs", "middle.rs", "two.rs"),
        ("src/middle.rs", "one.rs", "two.rs"),
        ("src/gen", "../variants/a", "../variants/b"),
        ("src/odd.rs", "../variants/a", "../variants/b"),
    ] {
        project.link(after, link);
        let every = set(&["calls_f", "calls_g", "others"]);
        assert_eq!(project.selected(), every, "{link} to {after}");
        project.link(before, link);
    }
    assert_eq!(project.selected(), set(&[]));
}

// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies REQ-UNCERTAIN-CHANGES
#[test]
fn a_link_selects_every_package_that_compiles_through_it() {
    let project = workspace();
    project.collect();
    project.link("two.rs", "crates/alpha/shared.rs");
    let every = set(&["alpha", "beta", "gamma", "delta", "runner"]);
    assert_eq!(project.selected(), every);
}

// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies REQ-UNCERTAIN-CHANGES
#[test]
fn no_rule_explains_a_link_to_a_rust_file() {
    let project = workspace();
    project.write(
        "ws/Cargo.toml",
        "[workspace]\nmembers = [\"crates/*\"]\nresolver = \"3\"\n\n\
         [workspace.metadata.ripple]\nversion = 1\n\n\
         [[workspace.metadata.ripple.rule]]\npaths = [\"**/shared.rs\"]\nfilterset = \"none()\"\n",
    );
    project.collect();
    project.link("two.rs", "crates/alpha/shared.rs");
    let every = set(&["alpha", "beta", "gamma", "delta", "runner"]);
    assert_eq!(project.selected(), every);
}

/// Git ignores the link, so no comparison shows where it leads.
// @mara verifies ADR-BASELINE-VALUE
#[test]
fn an_ignored_link_to_a_rust_file_keeps_the_gap_of_a_thread_local_variable() {
    let project = Project::new();
    let library = "mod a;\nthread_local! { static KEY: u8 = const { a::N }; }\n\
                   #[test] fn reads() { KEY.with(|key| assert_eq!(*key, 1)); }\n";
    project.package("", "app", "", library);
    project.write("ws/src/one.rs", "pub const N: u8 = 1;\n");
    project.link("one.rs", "src/a.rs");
    project.write("ws/src/.gitignore", "a.rs\n");
    let report = project.ripple(&["collect", "--full"]);
    assert_eq!(report["gaps"].as_array().unwrap().len(), 1, "{report}");

    project.write("ws/src/.gitignore", "");
    project.collect();
}

// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies REQ-ITEM-CHANGES
#[test]
fn an_edit_to_a_linked_rust_file_selects_by_function() {
    let project = Project::new();
    project.package("", "app", "", &format!("mod a;\n{TESTS}"));
    project.write("ws/src/one.rs", ONE);
    project.link("middle.rs", "src/a.rs");
    project.link("one.rs", "src/middle.rs");
    project.collect();
    project.write("ws/src/one.rs", TWO);
    assert_eq!(project.selected(), set(&["calls_f"]));
    project.write("ws/src/one.rs", &format!("// Why.\n{ONE}"));
    assert_eq!(project.selected(), set(&[]));
}

// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies REQ-ITEM-CHANGES
#[test]
fn a_workspace_without_links_selects_by_function() {
    let project = Project::new();
    project.package("", "app", "", &format!("mod a;\n{TESTS}"));
    project.write("ws/src/a.rs", ONE);
    project.collect();
    project.write("ws/src/a.rs", TWO);
    assert_eq!(project.selected(), set(&["calls_f"]));
}
