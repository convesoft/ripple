//! Runs `cargo ripple` on disposable workspaces that compile files without the extension `rs` or Rust
//! files of another package, or read files in a build script.

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::symlink;
use std::process::{Command, Output};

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
        let output = self.output(&[&args[..1], &["--json"], &args[1..]].concat());
        assert!(
            output.status.success() || args == ["select"] && output.status.code() == Some(4),
            "{output:?}"
        );
        serde_json::from_slice(&output.stdout).unwrap()
    }

    /// Commit everything and run a command.
    fn output(&self, args: &[&str]) -> Output {
        self.commit();
        Command::new(env!("CARGO_BIN_EXE_cargo-ripple"))
            .arg("ripple")
            .args(args)
            .current_dir(self.base.join("ws"))
            .env_clear()
            .envs(&self.environment)
            .output()
            .unwrap()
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

    /// Make `path` a symbolic link, in place of an earlier one.
    fn link(&self, target: &str, path: &str) {
        let link = self.base.join("ws").join(path);
        drop(fs::remove_file(&link));
        symlink(target, link).unwrap();
    }

    /// The names of the selected tests, or `None` for the full suite.
    fn selected(&self) -> Option<BTreeSet<String>> {
        let report = self.ripple(&["select"]);
        let name = |test: &Json| test["test"].as_str().unwrap().to_owned();
        Some(report["tests"].as_array()?.iter().map(name).collect())
    }

    /// The names of the tests that fail in a full run of nextest without Ripple.
    fn failing(&self) -> BTreeSet<String> {
        let output = Command::new("cargo")
            .args(["nextest", "run", "--no-fail-fast", "--color=never"])
            .current_dir(self.base.join("ws"))
            .env_clear()
            .envs(&self.environment)
            .output()
            .unwrap();
        let text = String::from_utf8(output.stderr).unwrap();
        assert!(text.contains("Summary"), "{text}");
        let failures = text.lines().filter(|line| line.trim().starts_with("FAIL "));
        let name = |line: &str| line.split_whitespace().last().unwrap().to_owned();
        failures.map(name).collect()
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

/// Two packages without a dependency between them. Each has a test with its name.
fn separate(alpha: &str, beta: &str) -> Project {
    let project = Project::new();
    project.write(
        "ws/Cargo.toml",
        "[workspace]\nmembers = [\"alpha\", \"beta\"]\nresolver = \"3\"\n",
    );
    project.write("ws/alpha/Cargo.toml", &manifest("alpha", ""));
    project.write("ws/alpha/src/lib.rs", alpha);
    project.write("ws/beta/Cargo.toml", &manifest("beta", ""));
    project.write("ws/beta/src/lib.rs", beta);
    project
}

/// Every link here belongs to `alpha`, and only `beta` compiles a file through one.
// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies REQ-UNCERTAIN-CHANGES
#[test]
fn a_link_to_an_included_file_selects_the_packages_that_compile_through_it() {
    let project = separate(
        "#[test] fn alpha() {}\n",
        "mod file { include!(\"../../alpha/defs.in\"); }\n\
         mod again { include!(\"../../alpha/alias.in\"); }\n\
         mod directory { include!(\"../../alpha/linked/defs.in\"); }\n\
         #[test] fn reads() { assert!(file::N + again::N + directory::N > 0); }\n\
         #[test] fn calls() { assert_eq!(file::one() + again::one() + directory::one(), 3); }\n",
    );
    let second = DEFS.replace("N: u8 = 1", "N: u8 = 2");
    project.write("ws/alpha/one.in", DEFS);
    project.write("ws/alpha/sets/v1/defs.in", DEFS);
    project.link("one.in", "alpha/defs.in");
    project.link("one.in", "alpha/alias.in");
    // The compiler names `linked` alone.
    project.link("middle", "alpha/linked");
    project.link("sets/v1", "alpha/middle");
    project.write("ws/alpha/two.in", &second);
    project.write("ws/alpha/sets/v2/defs.in", &second);
    project.collect();

    let every = set(&["alpha", "calls", "reads"]);
    for (link, before, after) in [
        ("alpha/defs.in", "one.in", "two.in"),
        ("alpha/alias.in", "one.in", "two.in"),
        ("alpha/linked", "middle", "sets/v2"),
        ("alpha/middle", "sets/v1", "sets/v2"),
    ] {
        project.link(after, link);
        assert_eq!(project.selected(), every, "{link}");
        project.link(before, link);
    }
    assert_eq!(project.selected(), set(&[]));

    project.link("two.in", "alpha/defs.in");
    project.link("two.in", "alpha/alias.in");
    let report = project.ripple(&["collect", "--diff"]);
    assert_eq!(
        (&report["ran"], &report["retained"]),
        (&json!(3), &json!(0))
    );
    assert_eq!(project.selected(), set(&[]));
    let after = |path| project.selected_after(path, "N: u8", "M: u8 = 3;\npub const N: u8");
    assert_eq!(after("alpha/two.in"), every);
    assert_eq!(after("alpha/one.in"), set(&["alpha"]));
}

/// Git ignores the link, so no comparison shows where it leads.
// @mara verifies ADR-BASELINE-VALUE
#[test]
fn an_ignored_link_to_an_included_file_keeps_the_gap_of_a_thread_local_variable() {
    let project = package(
        "thread_local! { static KEY: u8 = const { N }; }\n\
         #[test] fn reads() { KEY.with(|key| assert_eq!(*key, 1)); }\n",
    );
    project.write("ws/src/.gitignore", "defs.in\n");
    let defs = project.base.join("ws/src/defs.in");
    fs::rename(&defs, defs.with_file_name("one.in")).unwrap();
    project.link("one.in", "src/defs.in");
    let report = project.ripple(&["collect", "--full"]);
    assert_eq!(report["gaps"].as_array().unwrap().len(), 1, "{report}");

    project.write("ws/src/.gitignore", "");
    project.collect();
}

// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies REQ-UNCERTAIN-CHANGES
#[test]
fn an_included_file_outside_every_package_without_hits_selects_the_full_suite() {
    let project = separate(
        "pub const MANIFEST: &str = include_str!(\"../../Cargo.toml\");\n\
         #[test] fn alpha() { assert!(!MANIFEST.is_empty()); }\n",
        "#[test] fn beta() { assert!(std::fs::read(\"../Cargo.toml\").is_ok()); }\n",
    );
    project.collect();
    let selected = project.selected_after("Cargo.toml", "[workspace]", "# Why.\n[workspace]");
    assert_eq!(selected, None);
}

/// The records of the first build stay in the build directory.
// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies ADR-BASELINE-VALUE
#[test]
fn a_build_with_other_features_adds_no_package_to_an_included_file() {
    let project = separate(
        "include!(\"../defs.in\");\n#[test] fn alpha() { assert_eq!(one(), N); }\n",
        "#[cfg(feature = \"a\")]\ninclude!(\"../../alpha/defs.in\");\n#[test] fn beta() {}\n",
    );
    project.write("ws/alpha/defs.in", DEFS);
    let features = manifest("beta", "") + "\n[features]\na = []\n";
    project.write("ws/beta/Cargo.toml", &features);
    let edit = || project.selected_after("alpha/defs.in", "N: u8 = 1", "N: u8 = 1 + 0");

    project.ripple(&["collect", "--full", "--", "--features", "a"]);
    project.collect();
    assert_eq!(edit(), set(&["alpha"]));
    project.edit(
        "beta/src/lib.rs",
        "fn beta() {}",
        "fn beta() { assert!(true); }",
    );
    project.ripple(&["collect", "--diff"]);
    assert_eq!(edit(), set(&["alpha"]));
}

/// The rules of a manifest, each with its path pattern and its filterset.
fn rules(scope: &str, rules: &[(&str, &str)]) -> String {
    let mut text = format!("\n[{scope}.metadata.ripple]\nversion = 1\n");
    for (pattern, filterset) in rules {
        text += &format!(
            "[[{scope}.metadata.ripple.rule]]\npaths = [\"{pattern}\"]\n\
             filterset = \"{filterset}\"\n"
        );
    }
    text
}

fn silenced(path: &str, rules: &[usize]) -> Json {
    let rule = |rule| format!("workspace.metadata.ripple.rule[{rule}]");
    json!([{ "path": path, "rules": rules.iter().map(rule).collect::<Vec<_>>() }])
}

// @mara verifies REQ-INPUT-RULES
// @mara verifies ADR-CHANGE-EFFECTS
#[test]
fn a_rule_adds_its_tests_to_those_that_compile_the_file() {
    let project = Project::new();
    let manifest = manifest("app", "") + &rules("package", &[("src/**", "test(=hosts)")]);
    project.write("ws/Cargo.toml", &manifest);
    project.write("ws/src/value.txt", "1");
    let library = "pub fn one() -> u8 { 1 }\n\
                   #[test] fn reads() { assert_eq!(include_str!(\"value.txt\"), \"1\"); }\n\
                   #[test] fn hosts() {}\n\
                   #[test] fn calls() { assert_eq!(one(), 1); }\n";
    project.write("ws/src/lib.rs", library);
    project.collect();
    // The rule changes nothing for a Rust file.
    let selected = project.selected_after("src/lib.rs", "{ 1 }", "{ 1 + 0 }");
    assert_eq!(selected, set(&["calls", "hosts"]));

    project.write("ws/src/value.txt", "2");
    assert_eq!(project.selected(), set(&["calls", "hosts", "reads"]));
    assert_eq!(project.ripple(&["select"])["silenced"], json!([]));

    let output = project.output(&["run", "--json", "--", "--no-fail-fast"]);
    let report: Json = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["outcome"], "tests-failed", "{report}");
    assert_eq!(report["failed"].as_array().unwrap().len(), 1, "{report}");
    assert_eq!(report["failed"][0]["test"], "reads");

    project.edit("src/lib.rs", "\"1\"", "\"2\"");
    let report = project.ripple(&["collect", "--diff"]);
    assert_eq!(report["ran"], json!(3));
    assert_eq!(report["silenced"], json!([]));
    assert_eq!(project.selected(), set(&[]));
}

/// The rules have the shape of those in Mara. `cli` and `docs` each include files, and `host` holds
/// the tests that the rules name.
// @mara verifies REQ-INPUT-RULES
// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies ADR-SELECT-REPORT
// @mara verifies ADR-COLLECT-REPORT
// @mara verifies ADR-RUN-REPORT
// @mara verifies ADR-BASELINE-VALUE
#[test]
fn only_rules_that_select_nothing_silence_a_compiled_file() {
    let project = Project::new();
    let rules = [
        ("crates/cli/src/**", "test(=hosts)"),
        ("*.md", " none( ) "),
        ("crates/docs/**", "none()"),
        ("web/**", "test(=hosts)"),
        ("crates/cli/fixtures/**", "test(=hosts)"),
        ("**/nothing.txt", "test(=no_such_test)"),
    ];
    let workspace = "[workspace]\nmembers = [\"crates/*\"]\nresolver = \"3\"\n";
    project.write(
        "ws/Cargo.toml",
        &(workspace.to_owned() + &self::rules("workspace", &rules)),
    );
    for (package, library) in [
        (
            "cli",
            "const GUIDE: &str = include_str!(\"cli/guide.md\");\n\
             const CATALOG: &str = include_str!(\"cli/catalog.toml\");\n\
             #[test] fn guide() { assert!(!GUIDE.is_empty()); }\n\
             #[test] fn catalog() { assert!(!CATALOG.is_empty()); }\n\
             #[test] fn opens() { assert!(std::fs::read(\"fixtures/page.txt\").is_ok()); }\n",
        ),
        (
            "docs",
            "const NOTHING: &str = include_str!(\"../../../shared/nothing.txt\");\n\
             const WEB: &str = include_str!(\"../../../web/compiled.txt\");\n\
             #[test] fn items() { assert_ne!(include_str!(\"items.md\"), \"\"); }\n\
             #[test] fn sizes() { assert!(NOTHING.len() + WEB.len() > 0); }\n",
        ),
        ("host", "#[test] fn hosts() {}\n"),
    ] {
        let directory = format!("ws/crates/{package}");
        project.write(&format!("{directory}/Cargo.toml"), &manifest(package, ""));
        project.write(&format!("{directory}/src/lib.rs"), library);
    }
    let (guide, catalog) = (
        "crates/cli/src/cli/guide.md",
        "crates/cli/src/cli/catalog.toml",
    );
    let items = "crates/docs/src/items.md";
    for path in [
        guide,
        catalog,
        items,
        "crates/cli/fixtures/page.txt",
        "shared/nothing.txt",
        "web/compiled.txt",
        "web/page.txt",
        "notes.md",
    ] {
        project.write(&format!("ws/{path}"), "first\n");
    }
    project.collect();
    let after = |path: &str| {
        project.edit(path, "first", "second");
        let report = project.ripple(&["select"]);
        let selected = project.selected();
        project.edit(path, "second", "first");
        (selected, report["silenced"].clone())
    };

    let none = json!([]);
    let cli = set(&["catalog", "guide", "hosts", "opens"]);
    assert_eq!(after(catalog), (cli.clone(), none.clone()));
    // One of the two rules names tests.
    assert_eq!(after(guide), (cli, none.clone()));
    // No package lies around these files, so they need the full suite, as without a rule. A
    // filterset without a match still names tests.
    for path in ["shared/nothing.txt", "web/compiled.txt"] {
        assert_eq!(after(path), (None, none.clone()));
    }

    // No crate compiles these files, so the rule decides alone.
    let hosts = set(&["hosts"]);
    assert_eq!(after("web/page.txt"), (hosts.clone(), none.clone()));
    let fixture = "crates/cli/fixtures/page.txt";
    assert_eq!(after(fixture), (hosts, none.clone()));
    assert_eq!(after("notes.md"), (set(&[]), none.clone()));

    let expected = silenced(items, &[1, 2]);
    assert_eq!(after(items), (set(&[]), expected.clone()));
    // A full suite does not hide the list.
    project.write("ws/unknown.txt", "");
    assert_eq!(after(items), (None, expected.clone()));
    fs::remove_file(project.base.join("ws/unknown.txt")).unwrap();

    project.edit(items, "first", "second");
    let line = "silenced: crates/docs/src/items.md (workspace.metadata.ripple.rule[1], \
                workspace.metadata.ripple.rule[2])\n";
    let output = project.output(&["select"]);
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains(line), "{text}");
    let report = project.ripple(&["run"]);
    assert_eq!(
        (&report["executed"], &report["silenced"]),
        (&json!(0), &expected)
    );
    let report = project.ripple(&["collect", "--diff"]);
    assert_eq!(
        (&report["ran"], &report["silenced"]),
        (&json!(0), &expected)
    );
    // The refresh accepted the edit.
    assert_eq!(project.ripple(&["select"])["silenced"], none);
}

/// `reader` includes `outside.txt`, and the filterset of the rule for `pattern` is wrong.
fn misruled(pattern: &str) -> Project {
    let project = Project::new();
    let workspace = "[workspace]\nmembers = [\"reader\"]\nresolver = \"3\"\n";
    let rules = rules("workspace", &[(pattern, "no_such_predicate(x)")]);
    project.write("ws/Cargo.toml", &format!("{workspace}{rules}"));
    project.write("ws/reader/Cargo.toml", &manifest("reader", ""));
    let library =
        "#[test] fn reads() { assert!(!include_str!(\"../../outside.txt\").is_empty()); }\n";
    project.write("ws/reader/src/lib.rs", library);
    project.write("ws/outside.txt", "1");
    project.write("ws/reader/data.txt", "1");
    project.collect();
    project
}

/// Every command names the wrong filterset, and the baseline stays as it is.
fn assert_rule_rejected(project: &Project) {
    let baseline = project.ripple(&["status"])["baseline"].clone();
    let baseline = || fs::read(baseline.as_str().unwrap()).unwrap();
    let before = baseline();
    let reports = [&["select"][..], &["run"], &["collect", "--diff"]].map(|args| {
        let output = project.output(&[args, &["--json"]].concat());
        serde_json::from_slice::<Json>(&output.stdout).unwrap()
    });
    let kept = baseline() == before;
    let outcomes = reports.each_ref().map(|report| &report["outcome"]);
    assert_eq!((outcomes, kept), ([&json!("error"); 3], true));

    for report in &reports {
        let reason = report["failure"]["reason"].as_str().unwrap();
        for part in ["ripple.rule[0].filterset", "no_such_predicate(x)"] {
            assert!(reason.contains(part), "{report}");
        }
    }
    let [select, run, collect] = &reports;
    assert_eq!(select["selection"], Json::Null, "{select}");
    assert_eq!(run["executed"], json!(0), "{run}");
    assert_eq!(collect["cause"], "discovery-failed", "{collect}");
    let unbounded = json!(["outside.txt"]);
    assert_eq!(collect["fallback_paths"], unbounded, "{collect}");
}

// @mara verifies REQ-INPUT-RULES
// @mara verifies ADR-CHANGE-EFFECTS
#[test]
fn a_wrong_rule_for_a_file_that_needs_the_full_suite_is_an_error() {
    let project = misruled("outside.txt");
    project.write("ws/outside.txt", "2");
    assert_rule_rejected(&project);
}

/// The rule matches a file that a package bounds. Another change needs the full suite.
// @mara verifies REQ-INPUT-RULES
// @mara verifies ADR-CHANGE-EFFECTS
#[test]
fn a_wrong_rule_beside_a_change_that_needs_the_full_suite_is_an_error() {
    let project = misruled("reader/data.txt");
    project.write("ws/outside.txt", "2");
    // Without a matching rule, nothing asks nextest about the filterset.
    assert_eq!(project.selected(), None);
    project.write("ws/reader/data.txt", "2");
    assert_rule_rejected(&project);
}

/// Independent packages: `host` holds the test that the rule names, `reader` includes `shared.txt`,
/// and the script of `builder` passes on the text of the file at `input`.
fn scripted(input: &str, filterset: &str, members: &[&str]) -> Project {
    let project = Project::new();
    let workspace = format!("[workspace]\nmembers = {members:?}\nresolver = \"3\"\n");
    let rules = rules("workspace", &[("*.txt", filterset)]);
    project.write("ws/Cargo.toml", &(workspace + &rules));
    let reads = "#[test] fn reads() { assert_eq!(include_str!(\"../../shared.txt\"), \"1\"); }\n";
    let generated = "#[test] fn generated() { assert_eq!(env!(\"VALUE\"), \"1\"); }\n";
    let hosts = "#[test] fn hosts() {}\n";
    for (package, library) in [("reader", reads), ("builder", generated), ("host", hosts)] {
        project.write(&format!("ws/{package}/Cargo.toml"), &manifest(package, ""));
        project.write(&format!("ws/{package}/src/lib.rs"), library);
    }
    let script = format!(
        "fn main() {{\n\
             println!(\"cargo:rerun-if-changed={input}\");\n\
             let value = std::fs::read_to_string(\"{input}\").unwrap_or(\"1\".into());\n\
             println!(\"cargo:rustc-env=VALUE={{value}}\");\n\
         }}\n"
    );
    project.write("ws/builder/build.rs", &script);
    project
}

// @mara verifies REQ-INPUT-RULES
// @mara verifies ADR-CHANGE-EFFECTS
#[test]
fn a_rule_adds_its_tests_to_those_of_a_script_that_reads_the_file() {
    let every = ["reader", "builder", "host"];
    let project = scripted("../shared.txt", "test(=hosts)", &every);
    project.write("ws/shared.txt", "1");
    project.collect();
    project.write("ws/shared.txt", "2");
    let failing = ["generated", "reads"].map(str::to_owned).into();
    assert_eq!(project.failing(), failing);
    // No package lies around the file, so it needs the full suite, as without the rule.
    assert_eq!(project.selected(), None);
    assert_eq!(project.ripple(&["select"])["silenced"], json!([]));

    // The package around the file bounds the change.
    let project = scripted("value.txt", "test(=hosts)", &every);
    project.write("ws/shared.txt", "1");
    project.write("ws/builder/value.txt", "1");
    project.collect();
    project.write("ws/builder/value.txt", "2");
    assert_eq!(project.failing(), ["generated".to_owned()].into());
    assert_eq!(project.selected(), set(&["generated", "hosts"]));
}

// @mara verifies REQ-INPUT-RULES
// @mara verifies ADR-CHANGE-EFFECTS
#[test]
fn a_rule_does_not_hide_a_failure_that_a_script_causes() {
    let project = scripted("../shared.txt", "test(=hosts)", &["builder", "host"]);
    project.write("ws/shared.txt", "1");
    project.collect();
    project.write("ws/shared.txt", "2");
    assert_eq!(project.failing(), ["generated".to_owned()].into());
    assert_eq!(project.selected(), None);

    let output = project.output(&["run", "--json", "--", "--no-fail-fast"]);
    let report: Json = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["outcome"], "tests-failed", "{report}");
    assert_eq!(report["failed"][0]["test"], "generated", "{report}");
    let output = project.output(&["collect", "--diff", "--json"]);
    assert!(!output.status.success(), "{output:?}");
    // The baseline still waits for the change.
    assert_eq!(project.selected(), None);
}

// @mara verifies REQ-INPUT-RULES
// @mara verifies ADR-CHANGE-EFFECTS
#[test]
fn a_rule_adds_its_tests_to_those_of_a_script_that_waits_for_the_file() {
    let project = scripted("../flag.txt", "test(=hosts)", &["builder", "host"]);
    let script = "fn main() {\n\
                      println!(\"cargo:rerun-if-changed=../flag.txt\");\n\
                      println!(\"cargo:rustc-check-cfg=cfg(flag)\");\n\
                      if std::path::Path::new(\"../flag.txt\").exists() {\n\
                          println!(\"cargo:rustc-cfg=flag\");\n\
                      }\n\
                  }\n";
    project.write("ws/builder/build.rs", script);
    let library = "#[test] fn generated() { assert!(!cfg!(flag)); }\n";
    project.write("ws/builder/src/lib.rs", library);
    project.collect();
    project.write("ws/flag.txt", "");
    assert_eq!(project.failing(), ["generated".to_owned()].into());
    assert_eq!(project.selected(), None);
}

/// The user declares that the file affects no test. The report is all that shows the failure.
// @mara verifies REQ-INPUT-RULES
// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies ADR-SELECT-REPORT
#[test]
fn a_silenced_file_selects_nothing_whatever_part_of_the_build_reads_it() {
    let script = scripted("../shared.txt", "none()", &["reader", "builder", "host"]);
    script.write("ws/shared.txt", "1");

    let library = "#[test] fn reads() { assert_eq!(include_str!(\"data.txt\"), \"1\"); }\n";
    let macros = Project::new();
    let manifest = manifest("macros", "") + "\n[lib]\nproc-macro = true\n";
    let rules = rules("package", &[("*.txt", "none()")]);
    macros.write("ws/Cargo.toml", &(manifest + &rules));
    macros.write("ws/src/lib.rs", library);
    macros.write("ws/src/data.txt", "1");

    let cases = [
        (
            script,
            "shared.txt",
            "workspace",
            &["generated", "reads"][..],
        ),
        (macros, "src/data.txt", "package", &["reads"]),
    ];
    for (project, path, scope, failing) in cases {
        project.collect();
        project.write(&format!("ws/{path}"), "2");
        assert_eq!(Some(project.failing()), set(failing));
        let rule = format!("{scope}.metadata.ripple.rule[0]");
        let expected = json!([{ "path": path, "rules": [rule] }]);
        let report = project.ripple(&["select"]);
        assert_eq!(
            (&report["tests"], &report["silenced"]),
            (&json!([]), &expected)
        );
        for args in [&["run"][..], &["collect", "--diff"]] {
            let report = project.ripple(args);
            assert_eq!(report["silenced"], expected, "{report}");
        }
        assert_eq!(project.ripple(&["select"])["silenced"], json!([]));
    }
}

const FOREIGN: &str = "shared/src/code.rs";
/// Tests of a package that compiles [`FOREIGN`] as the module `code`, named after the package.
const FOREIGN_TESTS: &str = "const TWICE: u8 = code::twice(1);\n\
    #[test] fn NAME_limit() { assert_eq!(code::LIMIT, 1); }\n\
    #[test] fn NAME_twice() { assert_eq!(TWICE, 2); }\n\
    #[test] fn NAME_calls() { assert_eq!(code::called(), 1); }\n";

/// `included` and `pathed` compile a Rust file of `shared` and one outside every package, without a
/// dependency on `shared`. `user` depends on `included`, `scripted` has a build script that names
/// the file of `shared`, and `other` has no part in this.
fn foreign(filterset: Option<&str>) -> Project {
    let project = Project::new();
    let workspace = "[workspace]\nmembers = [\"shared\", \"included\", \"pathed\", \"user\", \
                     \"scripted\", \"other\"]\nresolver = \"3\"\n";
    let rules = filterset.map(|filterset| rules("workspace", &[("shared/**", filterset)]));
    project.write(
        "ws/Cargo.toml",
        &(workspace.to_owned() + &rules.unwrap_or_default()),
    );
    let tests = |name| FOREIGN_TESTS.replace("NAME", name);
    let included = "pub mod code { include!(\"../../shared/src/code.rs\"); }\n\
                    mod loose { include!(\"../../loose.rs\"); }\n\
                    #[test] fn included_loose() { assert_eq!(loose::called() + loose::N, 2); }\n";
    let pathed = "#[path = \"../../shared/src/code.rs\"]\nmod code;\n\
                  #[path = \"../../loose.rs\"]\nmod loose;\n\
                  #[test] fn pathed_loose() { assert_eq!(loose::N, 1); }\n";
    for (package, dependencies, library) in [
        (
            "shared",
            "",
            "pub mod code;\n#[test] fn own() {}\n".to_owned(),
        ),
        ("included", "", included.to_owned() + &tests("included")),
        ("pathed", "", pathed.to_owned() + &tests("pathed")),
        (
            "user",
            "included = { path = \"../included\" }\n",
            "#[test] fn user() { assert_eq!(included::code::LIMIT, 1); }\n".to_owned(),
        ),
        ("scripted", "", "#[test] fn scripted() {}\n".to_owned()),
        ("other", "", "#[test] fn other() {}\n".to_owned()),
    ] {
        project.write(
            &format!("ws/{package}/Cargo.toml"),
            &manifest(package, dependencies),
        );
        project.write(&format!("ws/{package}/src/lib.rs"), &library);
    }
    let script = "fn main() { println!(\"cargo:rerun-if-changed=../shared/src/code.rs\"); }\n";
    project.write("ws/scripted/build.rs", script);
    let code = "pub const LIMIT: u8 = 1;\n\
                pub const fn twice(value: u8) -> u8 { value * 2 }\n\
                pub fn called() -> u8 { 1 }\n";
    project.write(&format!("ws/{FOREIGN}"), code);
    let loose = "pub const N: u8 = 1;\npub fn called() -> u8 { 1 }\n";
    project.write("ws/loose.rs", loose);
    project
}

/// What an edit to [`FOREIGN`] selects if a hit need not name the changed code.
fn every_foreign() -> Option<BTreeSet<String>> {
    set(&[
        "included_calls",
        "included_limit",
        "included_loose",
        "included_twice",
        "own",
        "pathed_calls",
        "pathed_limit",
        "pathed_loose",
        "pathed_twice",
        "scripted",
        "user",
    ])
}

// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies REQ-UNCERTAIN-CHANGES
// @mara verifies REQ-ITEM-CHANGES
#[test]
fn a_rust_file_of_another_package_selects_every_package_that_compiles_it() {
    let project = foreign(None);
    project.collect();
    let after = |before, after| {
        project.edit(FOREIGN, before, after);
        let (selected, failing) = (project.selected(), project.failing());
        project.edit(FOREIGN, after, before);
        let selected = selected.unwrap();
        assert!(failing.is_subset(&selected), "{failing:?} {selected:?}");
        Some(selected)
    };
    let every = every_foreign();
    assert_eq!(after("LIMIT: u8 = 1", "LIMIT: u8 = 2"), every);
    assert_eq!(after("value * 2", "value * 3"), every);
    let added = "pub fn added() {}\npub const LIMIT";
    assert_eq!(after("pub const LIMIT", added), every);

    // Hits name this function. The build script adds only its own package.
    let callers = set(&["included_calls", "pathed_calls", "scripted"]);
    assert_eq!(after("{ 1 }", "{ 2 }"), callers);

    // No package bounds a constant outside every package.
    let loose = |before, after| project.selected_after("loose.rs", before, after);
    assert_eq!(loose("N: u8 = 1", "N: u8 = 2"), None);
    assert_eq!(loose("{ 1 }", "{ 2 }"), set(&["included_loose"]));

    project.edit(FOREIGN, "LIMIT: u8 = 1", "LIMIT: u8 = 1 + 0");
    project.ripple(&["collect", "--diff"]);
    assert_eq!(project.selected(), set(&[]));
    assert_eq!(after("1 + 0", "2 + 0"), every);
}

// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies REQ-INPUT-RULES
#[test]
fn no_rule_silences_a_rust_file_that_another_package_compiles() {
    for (filterset, added) in [("none()", None), ("test(=other)", Some("other"))] {
        let project = foreign(Some(filterset));
        project.collect();
        let mut every = every_foreign().unwrap();
        every.extend(added.map(str::to_owned));
        // The rule keeps out the script, which only names the file.
        if added.is_none() {
            every.remove("scripted");
        }
        project.edit(FOREIGN, "LIMIT: u8 = 1", "LIMIT: u8 = 2");
        assert_eq!(project.selected(), Some(every), "{filterset}");
    }
}

/// Code that runs during compilation leaves no hit, whatever package holds its file.
// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies REQ-UNCERTAIN-CHANGES
#[test]
fn a_function_that_a_procedural_macro_of_another_package_compiles_selects_its_users() {
    let project = Project::new();
    let members = "[\"shared\", \"maker\", \"user\", \"other\"]";
    let workspace = format!("[workspace]\nmembers = {members}\nresolver = \"3\"\n");
    project.write("ws/Cargo.toml", &workspace);
    let maker = manifest("maker", "") + "\n[lib]\nproc-macro = true\n";
    let on_maker = manifest("user", "maker = { path = \"../maker\" }\n");
    let user = "#[test] fn user() { assert_eq!(maker::value!(), 1); }\n";
    for (package, manifest, library) in [
        (
            "shared",
            manifest("shared", ""),
            "pub mod code;\n\
             #[test] fn calls() { assert!(code::value() > 0); }\n\
             #[test] fn idles() {}\n",
        ),
        (
            "maker",
            maker,
            "#[path = \"../../shared/src/code.rs\"]\nmod code;\n\
             #[proc_macro]\n\
             pub fn value(_: proc_macro::TokenStream) -> proc_macro::TokenStream {\n\
                 code::value().to_string().parse().unwrap()\n\
             }\n",
        ),
        ("user", on_maker, user),
        ("other", manifest("other", ""), "#[test] fn other() {}\n"),
    ] {
        project.write(&format!("ws/{package}/Cargo.toml"), &manifest);
        project.write(&format!("ws/{package}/src/lib.rs"), library);
    }
    project.write(&format!("ws/{FOREIGN}"), "pub fn value() -> u8 { 1 }\n");
    project.collect();
    project.edit(FOREIGN, "{ 1 }", "{ 2 }");
    assert_eq!(project.failing(), ["user".to_owned()].into());
    // A hit names the function for `calls`.
    assert_eq!(project.selected(), set(&["calls", "user"]));
}

/// `bridge` compiles a file of `shared` and one outside every package. The build script of `built`
/// and the procedural macro `maker` call it.
// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies REQ-UNCERTAIN-CHANGES
#[test]
fn a_function_of_another_package_that_a_library_runs_at_compile_time_selects_its_callers() {
    let project = Project::new();
    let members = "[\"shared\", \"bridge\", \"built\", \"maker\", \"user\", \"other\"]";
    let workspace = format!("[workspace]\nmembers = {members}\nresolver = \"3\"\n");
    project.write("ws/Cargo.toml", &workspace);
    let on_bridge = "bridge = { path = \"../bridge\" }\n";
    let built = manifest("built", "") + "\n[build-dependencies]\n" + on_bridge;
    let maker = manifest("maker", on_bridge) + "\n[lib]\nproc-macro = true\n";
    let on_maker = manifest("user", "maker = { path = \"../maker\" }\n");
    for (package, manifest, library) in [
        (
            "shared",
            manifest("shared", ""),
            "pub mod code;\n\
             #[test] fn shared_calls() { assert!(code::value() > 0); }\n\
             #[test] fn shared_idles() {}\n",
        ),
        (
            "bridge",
            manifest("bridge", ""),
            "#[path = \"../../shared/src/code.rs\"]\npub mod code;\n\
             #[path = \"../../loose.rs\"]\npub mod loose;\n\
             pub fn sum() -> u8 { code::value() + loose::value() }\n\
             #[test] fn bridge_calls() { assert!(sum() > 0); }\n\
             #[test] fn bridge_idles() {}\n",
        ),
        (
            "built",
            built,
            "include!(concat!(env!(\"OUT_DIR\"), \"/made.rs\"));\n\
             #[test] fn built() { assert_eq!(SUM, 2); }\n",
        ),
        (
            "maker",
            maker,
            "#[proc_macro]\n\
             pub fn sum(_: proc_macro::TokenStream) -> proc_macro::TokenStream {\n\
                 bridge::sum().to_string().parse().unwrap()\n\
             }\n",
        ),
        (
            "user",
            on_maker,
            "#[test] fn user() { assert_eq!(maker::sum!(), 2); }\n",
        ),
        ("other", manifest("other", ""), "#[test] fn other() {}\n"),
    ] {
        project.write(&format!("ws/{package}/Cargo.toml"), &manifest);
        project.write(&format!("ws/{package}/src/lib.rs"), library);
    }
    let script = "fn main() {\n\
                      println!(\"cargo::rerun-if-changed=build.rs\");\n\
                      let made = format!(\"const SUM: u8 = {};\", bridge::sum());\n\
                      let out = std::env::var(\"OUT_DIR\").unwrap();\n\
                      std::fs::write(out + \"/made.rs\", made).unwrap();\n\
                  }\n";
    project.write("ws/built/build.rs", script);
    for file in [FOREIGN, "loose.rs"] {
        project.write(&format!("ws/{file}"), "pub fn value() -> u8 { 1 }\n");
    }
    project.collect();
    // Hits name the function for every test that runs it.
    let callers = ["bridge_calls", "built", "shared_calls", "user"];
    for (file, expected) in [
        (FOREIGN, &callers[..]),
        ("loose.rs", &["bridge_calls", "built", "user"]),
    ] {
        project.edit(file, "{ 1 }", "{ 2 }");
        let failing = ["built".to_owned(), "user".to_owned()].into();
        assert_eq!(project.failing(), failing, "{file}");
        assert_eq!(project.selected(), set(expected), "{file}");
        project.edit(file, "{ 2 }", "{ 1 }");
        let comment = "// Why.\npub fn value";
        let selected = project.selected_after(file, "pub fn value", comment);
        assert_eq!(selected, set(&[]), "{file}");
    }
}

/// Git tracks files and a link in the target directory. `read` compiles them beside a file that its
/// build script generates there.
// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies REQ-WORKSPACE-CHANGES
#[test]
fn a_tracked_file_in_the_target_directory_selects_every_package_that_compiles_it() {
    let project = Project::new();
    let workspace = "[workspace]\nmembers = [\"hold\", \"read\", \"other\"]\nresolver = \"3\"\n";
    project.write("ws/Cargo.toml", workspace);
    let config = "[build]\ntarget-dir = \"hold/target\"\n";
    project.write("ws/.cargo/config.toml", config);
    let read = "mod included { include!(\"../../hold/target/manual.rs\"); }\n\
                #[path = \"../../hold/target/pathed.rs\"]\nmod pathed;\n\
                mod fragment { include!(\"../../alias/defs.in\"); }\n\
                mod linked { include!(\"../../hold/target/link.in\"); }\n\
                mod generated { include!(concat!(env!(\"OUT_DIR\"), \"/made.rs\")); }\n\
                #[test] fn included() { assert_eq!(included::X, 1); }\n\
                #[test] fn pathed() { assert_eq!(pathed::X, 1); }\n\
                #[test] fn fragment() { assert_eq!(fragment::N, 1); }\n\
                #[test] fn linked() { assert_eq!(linked::N, 1); }\n\
                #[test] fn calls() { assert_eq!(fragment::one() + pathed::one(), 2); }\n\
                #[test] fn generated() { assert_eq!(generated::G, 1); }\n";
    for (package, library) in [
        ("hold", "#[test] fn hold() {}\n"),
        ("read", read),
        ("other", "#[test] fn other() {}\n"),
    ] {
        project.write(&format!("ws/{package}/Cargo.toml"), &manifest(package, ""));
        project.write(&format!("ws/{package}/src/lib.rs"), library);
    }
    let script = "fn main() {\n\
                      println!(\"cargo:rerun-if-changed=build.rs\");\n\
                      let out = std::env::var(\"OUT_DIR\").unwrap();\n\
                      std::fs::write(out + \"/made.rs\", \"pub const G: u8 = 1;\").unwrap();\n\
                  }\n";
    project.write("ws/read/build.rs", script);
    project.write("ws/hold/target/manual.rs", "pub const X: u8 = 1;\n");
    let pathed = "pub const X: u8 = 1;\npub fn one() -> u8 { 1 }\n";
    project.write("ws/hold/target/pathed.rs", pathed);
    project.write("ws/hold/target/defs.in", DEFS);
    project.write("ws/hold/one.in", DEFS);
    project.write("ws/hold/two.in", DEFS);
    project.link("../one.in", "hold/target/link.in");
    project.link("hold/target", "alias");
    project.commit();
    let tracked = ["manual.rs", "pathed.rs", "defs.in", "link.in"];
    let tracked = tracked.map(|name| format!("hold/target/{name}"));
    let mut add = vec!["add", "--force"];
    add.extend(tracked.iter().map(String::as_str));
    git(&project.base.join("ws"), &add);
    project.collect();
    assert_eq!(project.selected(), set(&[]));

    let of_read = [
        "calls",
        "fragment",
        "generated",
        "included",
        "linked",
        "pathed",
    ];
    let every = set(&[&of_read[..], &["hold"]].concat());
    for (path, before, after, failing) in [
        (
            "hold/target/manual.rs",
            "X: u8 = 1",
            "X: u8 = 2",
            "included",
        ),
        ("hold/target/pathed.rs", "X: u8 = 1", "X: u8 = 2", "pathed"),
        ("hold/target/defs.in", "N: u8 = 1", "N: u8 = 2", "fragment"),
        ("hold/one.in", "N: u8 = 1", "N: u8 = 2", "linked"),
    ] {
        project.edit(path, before, after);
        assert_eq!(project.failing(), [failing.to_owned()].into(), "{path}");
        assert_eq!(project.selected(), every, "{path}");
        project.edit(path, after, before);
    }
    let selected = project.selected_after("hold/target/pathed.rs", "{ 1 }", "{ 2 }");
    assert_eq!(selected, set(&["calls"]));
    project.link("../two.in", "hold/target/link.in");
    assert_eq!(project.selected(), every);

    // A refresh keeps the record, and what the script generated never becomes an input.
    project.ripple(&["collect", "--diff"]);
    assert_eq!(project.selected(), set(&[]));
    let path = "hold/target/manual.rs";
    let selected = project.selected_after(path, "X: u8 = 1", "X: u8 = 2");
    assert_eq!(selected, every);
}
