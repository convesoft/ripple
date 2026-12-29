//! What a change to a file that a build script reads selects, through the real Cargo and nextest.
//! `app` includes the code that its script generates, `user` depends on `app`, and `one` stands
//! alone. At the end, the same for a variable that a script names.

use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::{PermissionsExt as _, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value as Json;

mod common;
use common::{git, write};
#[path = "common/project.rs"]
mod project;
use project::Project;

const RIPPLE: &str = env!("CARGO_BIN_EXE_cargo-ripple");

/// Starts each script. `generate` writes the constant that the crate includes.
const GENERATE: &str = r#"
fn generate(value: &str) {
    let made = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("made.rs");
    std::fs::write(made, format!("pub const KEY: u8 = {};", value.trim())).unwrap();
}
"#;

const ONE: &str = "\
pub fn value() -> u8 { 1 }
pub fn rest() -> u8 { 1 }
#[test] fn other() { assert!(value() > 0); }
#[test] fn idle() { assert!(rest() > 0); }
";

/// The tests that see what the script generated.
const READERS: [&str; 2] = ["app reads", "user uses"];

/// Commit the workspace from [`prepared`] and collect a baseline.
fn collected(script: &str, ignored: &str, files: &[(&str, &str)]) -> Project {
    let project = prepared(script, ignored, files);
    project.commit();
    project.collect("--full");
    project
}

/// A workspace in which `script` is the build script of `app`. Ignore `ignored` and write `files`
/// as they are, also over a file of the workspace.
fn prepared(script: &str, ignored: &str, files: &[(&str, &str)]) -> Project {
    let project = Project::new();
    let root = project.root();
    write(
        &root,
        "Cargo.toml",
        "[workspace]\nmembers = [\"app\", \"one\", \"user\"]\nresolver = \"3\"\n",
    );
    for (name, dependency) in [
        ("app", ""),
        ("one", ""),
        ("user", "app = { path = \"../app\" }"),
    ] {
        let manifest = format!(
            "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
             [dependencies]\n{dependency}\n"
        );
        write(&root, format!("{name}/Cargo.toml"), &manifest);
    }
    write(&root, "app/build.rs", &format!("{script}{GENERATE}"));
    let app = "include!(concat!(env!(\"OUT_DIR\"), \"/made.rs\"));\n\
               pub fn free() -> u8 { 1 }\n\
               #[test] fn reads() { assert!(KEY > 0); }\n\
               #[test] fn frees() { assert!(free() > 0); }\n";
    write(&root, "app/src/lib.rs", app);
    write(&root, "one/src/lib.rs", ONE);
    let user = "#[test] fn uses() { assert!(app::KEY > 0); }\n";
    write(&root, "user/src/lib.rs", user);
    write(
        &root,
        ".gitignore",
        &format!("target/\nCargo.lock\n{ignored}\n"),
    );
    for (path, text) in files {
        write(&root, path, text);
    }
    git(&root, &["init", "-q"]);
    project
}

/// A script that generates code from the text of `path` and names `named` for Cargo.
fn reading(path: &str, named: &str) -> String {
    format!(
        "fn main() {{\n\
             println!(\"cargo::rerun-if-changed={named}\");\n\
             generate(&std::fs::read_to_string(\"{path}\").unwrap());\n\
         }}\n"
    )
}

/// A script that generates code from the size of `path`, which can be Rust.
fn measuring(path: &str) -> String {
    format!(
        "fn main() {{\n\
             println!(\"cargo:rerun-if-changed={path}\");\n\
             generate(&std::fs::read(\"{path}\").unwrap().len().to_string());\n\
         }}\n"
    )
}

impl Project {
    fn root(&self) -> PathBuf {
        self.base.join("ws")
    }

    fn commit(&self) {
        git(&self.root(), &["add", "."]);
        git(
            &self.root(),
            &["commit", "-q", "--allow-empty", "-m", "change"],
        );
    }

    fn write_input(&self, path: &str, text: &str) {
        self.write(&format!("ws/{path}"), text);
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(RIPPLE)
            .arg("ripple")
            .args(args)
            .current_dir(self.root())
            .env_clear()
            .envs(&self.environment)
            .output()
            .unwrap()
    }

    fn collect(&self, mode: &str) -> Json {
        let output = self.run(&["collect", mode, "--json"]);
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        serde_json::from_slice(&output.stdout).unwrap()
    }

    fn report(&self) -> Json {
        let output = self.run(&["select", "--json"]);
        let report: Json = serde_json::from_slice(&output.stdout)
            .unwrap_or_else(|error| panic!("{error}: {output:?}"));
        assert_eq!(report["selection"], "tests", "{report}");
        report
    }

    /// The selected tests, each as its package and name.
    fn selected(&self) -> Vec<String> {
        let report = self.report();
        let tests = report["tests"].as_array().unwrap().iter();
        let names = tests.map(|test| {
            let field = |name: &str| test[name].as_str().unwrap();
            format!("{} {}", field("package"), field("test"))
        });
        names.collect()
    }

    /// Whether the tests that see the generated code are selected.
    fn selects_readers(&self) -> bool {
        let selected = self.selected();
        READERS
            .iter()
            .all(|name| selected.iter().any(|test| test == name))
    }
}

/// The whole of `app` and `user`, and nothing of `one`.
const APP: [&str; 3] = ["app frees", "app reads", "user uses"];

// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies REQ-UNCERTAIN-CHANGES
#[test]
fn a_text_file_of_another_package_selects_the_package_of_the_script() {
    let script = reading("../one/value.txt", "../one/value.txt");
    let project = collected(&script, "", &[("one/value.txt", "1")]);
    assert!(project.selected().is_empty());

    project.write_input("one/value.txt", "2");
    let mut all = APP.to_vec();
    all.splice(2..2, ["one idle", "one other"]);
    assert_eq!(project.selected(), all);
}

// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies REQ-UNCERTAIN-CHANGES
#[test]
fn a_module_of_the_script_selects_the_package_of_the_script() {
    let script = "#[path = \"../one/helper.rs\"]\nmod helper;\n\
                  fn main() {\n\
                      println!(\"cargo::rerun-if-changed=build.rs\");\n\
                      generate(&helper::value().to_string());\n\
                  }\n";
    let helper = "pub fn value() -> u8 { 1 }\n";
    let project = collected(script, "", &[("one/helper.rs", helper)]);

    project.write_input("one/helper.rs", &helper.replace('1', "2"));
    assert_eq!(project.selected(), APP);
    // The compiler lists a module like the text of `include_str!`.
    project.write_input("one/helper.rs", &format!("// Why.\n{helper}"));
    assert_eq!(project.selected(), APP);

    // Naming the script itself does not turn its comments into an input.
    project.write_input("one/helper.rs", helper);
    let source = fs::read_to_string(project.root().join("app/build.rs")).unwrap();
    project.write_input("app/build.rs", &format!("// Why.\n{source}"));
    assert!(project.selected().is_empty());
}

// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies REQ-UNCERTAIN-CHANGES
#[test]
fn a_rust_file_that_the_script_reads_as_text_selects_the_package_of_the_script() {
    let script = measuring("../one/src/input.rs");
    let input = "// Why.\nfn value() -> u8 { 1 }\n";
    let project = collected(&script, "", &[("one/src/input.rs", input)]);

    project.write_input("one/src/input.rs", &input.replace('1', "2"));
    assert_eq!(project.selected(), APP);
    // The script sees a comment too.
    project.write_input("one/src/input.rs", &format!("// Why.\n{input}"));
    assert_eq!(project.selected(), APP);
}

// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies ADR-COLLECTION-INPUTS
#[test]
fn a_file_that_git_ignores_selects_the_package_of_the_script() {
    let script = reading("value.txt", "value.txt");
    let project = collected(&script, "value.txt", &[("app/value.txt", "1")]);
    assert!(project.selected().is_empty());

    project.write_input("app/value.txt", "2");
    let report = project.report();
    assert_eq!(report["changes"][0]["path"], "app/value.txt");
    assert_eq!(report["changes"][0]["change"], "modified");
    assert_eq!(
        report["changes"][0]["causes"],
        serde_json::json!(["compile-time"])
    );
    assert_eq!(project.selected(), APP);

    // A refresh stores the new content, and the checkout still equals its commit.
    let refreshed = project.collect("--diff");
    assert_eq!(
        (&refreshed["ran"], &refreshed["retained"]),
        (&3.into(), &2.into())
    );
    assert!(project.selected().is_empty());
}

// @mara verifies ADR-COLLECTION-INPUTS
#[test]
fn a_test_can_write_an_ignored_input_of_a_script() {
    let script = reading("value.txt", "value.txt");
    let writes = "#[test] fn writes() { std::fs::write(\"../app/value.txt\", \"3\").unwrap(); }\n";
    let files = [("app/value.txt", "1"), ("one/tests/writes.rs", writes)];
    let project = collected(&script, "value.txt", &files);
    // The programs hold the content from before the run.
    assert_eq!(project.selected(), APP);
}

// @mara verifies ADR-CHANGE-EFFECTS
#[test]
fn a_directory_covers_every_file_below_it() {
    let files = [
        ("one/data/value.txt", "1"),
        ("one/data/deep/more.txt", "1"),
        ("one/data/local.key", "1"),
        ("one/database.txt", "1"),
    ];
    let script = "fn main() {\n\
                      println!(\"cargo::rerun-if-changed=../one/data\");\n\
                      println!(\"cargo::rerun-if-changed=linked\");\n\
                      generate(\"1\");\n\
                  }\n";
    let project = collected(script, "*.key", &files);
    let root = project.root();
    for path in [
        "one/data/deep/more.txt",
        "one/data/local.key",
        "one/data/new.key",
    ] {
        let before = fs::read_to_string(root.join(path)).ok();
        project.write_input(path, "2");
        assert!(project.selects_readers(), "{path}");
        match before {
            Some(text) => project.write_input(path, &text),
            None => fs::remove_file(root.join(path)).unwrap(),
        }
    }
    fs::remove_file(root.join("one/data/local.key")).unwrap();
    assert_eq!(project.selected(), APP);
    project.write_input("one/data/local.key", "1");
    // The name only starts with that of the directory.
    project.write_input("one/database.txt", "2");
    assert_eq!(project.selected(), ["one idle", "one other"]);
    project.write_input("one/database.txt", "1");

    // Cargo follows a link to a directory, and Git does not.
    fs::create_dir(root.join("app/linked")).unwrap();
    symlink("../../one/src", root.join("app/linked/sources")).unwrap();
    project.commit();
    project.collect("--diff");
    project.write_input("one/src/lib.rs", &ONE.replacen('1', "2", 1));
    assert_eq!(
        project.selected(),
        ["app frees", "app reads", "one other", "user uses"]
    );
}

// @mara verifies ADR-CHANGE-EFFECTS
#[test]
fn a_script_that_names_no_file_depends_on_its_package() {
    let script = "fn main() { generate(&std::fs::read_to_string(\"value.txt\").unwrap()); }\n";
    let project = collected(script, "", &[("app/value.txt", "1")]);

    project.write_input("app/value.txt", "2");
    assert_eq!(project.selected(), APP);
    project.write_input("app/value.txt", "1");

    // Cargo runs the script again even for a table that no other input holds.
    let manifest = fs::read_to_string(project.root().join("app/Cargo.toml")).unwrap();
    let table = "\n[package.metadata.key]\nvalue = 2\n";
    project.write_input("app/Cargo.toml", &format!("{manifest}{table}"));
    assert_eq!(project.selected(), APP);
    project.write_input("app/Cargo.toml", &manifest);

    // Code of the package stays with the tests that ran it.
    let library = fs::read_to_string(project.root().join("app/src/lib.rs")).unwrap();
    let edited = library.replace("free() -> u8 { 1 }", "free() -> u8 { 2 }");
    project.write_input("app/src/lib.rs", &edited);
    assert_eq!(project.selected(), ["app frees"]);
}

// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies REQ-DIFF-COLLECTION
#[test]
fn a_refresh_handles_the_input_once_and_other_edits_stay_narrow() {
    let script = measuring("../one/helper.rs");
    let helper = "pub fn value() -> u8 { 1 }\n";
    let project = collected(&script, "", &[("one/helper.rs", helper)]);
    let narrow = |from: &str, to: &str| {
        project.write_input("one/src/lib.rs", &ONE.replacen(from, to, 1));
        assert_eq!(project.selected(), ["one other"]);
        project.write_input("one/src/lib.rs", ONE);
    };
    narrow("{ 1 }", "{ 2 }");

    project.write_input("one/helper.rs", &helper.replace('1', "20"));
    project.commit();
    let refreshed = project.collect("--diff");
    assert_eq!(
        (&refreshed["ran"], &refreshed["retained"]),
        (&3.into(), &2.into())
    );
    assert!(project.selected().is_empty());
    narrow("{ 1 }", "{ 3 }");
}

// @mara verifies ADR-CHANGE-EFFECTS
#[test]
fn a_file_outside_every_package_selects_the_package_of_the_script() {
    let script = measuring("../shared/value.rs");
    let value = "fn value() -> u8 { 1 }\n";
    let project = collected(&script, "", &[("shared/value.rs", value)]);
    project.write_input("shared/value.rs", &value.replace('1', "20"));
    assert_eq!(project.selected(), APP);
}

/// A script that generates the number in the first comment of an included Rust file.
fn including(path: &str, named: &str) -> String {
    format!(
        "fn main() {{\n\
             println!(\"cargo::rerun-if-changed={named}\");\n\
             let comment = include_str!(\"{path}\").lines().next().unwrap();\n\
             generate(comment.trim_start_matches(\"// \"));\n\
         }}\n"
    )
}

// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies REQ-UNCERTAIN-CHANGES
#[test]
fn a_comment_in_a_rust_file_that_the_script_includes_as_text_selects_its_package() {
    let input = "// 1\nfn value() -> u8 { 1 }\n";
    for named in ["../one/src/input.rs", "build.rs"] {
        let script = including("../one/src/input.rs", named);
        let project = collected(&script, "", &[("one/src/input.rs", input)]);
        assert!(project.selected().is_empty());

        project.write_input("one/src/input.rs", &input.replace("// 1", "// 2"));
        assert_eq!(project.selected(), APP, "{named}");
        project.commit();
        assert_eq!(project.collect("--diff")["ran"], 3, "{named}");
        assert!(project.selected().is_empty());
    }
}

// @mara verifies ADR-CHANGE-EFFECTS
#[test]
fn a_script_that_names_its_directory_reads_its_own_comments() {
    let script = format!("// 1\n{}", including("build.rs", "."));
    let project = collected(&script, "", &[]);
    let source = fs::read_to_string(project.root().join("app/build.rs")).unwrap();
    project.write_input("app/build.rs", &source.replacen("// 1", "// 2", 1));
    assert_eq!(project.selected(), APP);
}

// @mara verifies ADR-CHANGE-EFFECTS
#[test]
fn a_build_with_other_features_does_not_describe_the_current_script() {
    let script = "#[cfg(feature = \"a\")]\n#[path = \"../one/data.rs\"]\nmod data;\n\
                  #[cfg(feature = \"a\")]\n#[path = \"../one/only.rs\"]\nmod only;\n\
                  fn main() {\n\
                      println!(\"cargo::rerun-if-changed=../one/data.rs\");\n\
                      let data = std::fs::read_to_string(\"../one/data.rs\").unwrap();\n\
                      generate(data.lines().next().unwrap().trim_start_matches(\"// \"));\n\
                  }\n";
    let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
                    [features]\na = []\n";
    let data = "// 1\npub fn value() -> u8 { 1 }\n";
    let files = [
        ("app/Cargo.toml", manifest),
        ("one/data.rs", data),
        ("one/only.rs", data),
    ];
    let project = prepared(script, "", &files);
    project.commit();
    let output = project.run(&["collect", "--full", "--", "--features=app/a"]);
    assert!(output.status.success(), "{output:?}");
    project.collect("--full");

    project.write_input("one/data.rs", &data.replace("// 1", "// 2"));
    assert_eq!(project.selected(), APP);
    project.write_input("one/data.rs", data);
    // Only the script of the earlier build compiled this file.
    project.write_input("one/only.rs", &data.replace("{ 1 }", "{ 2 }"));
    assert!(project.selected().is_empty());
}

// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies ADR-COLLECTION-INPUTS
#[test]
fn a_retargeted_link_on_the_way_to_an_input_selects_the_package_of_the_script() {
    for ignored in ["", "link"] {
        let script = reading("../one/link/value", "../one/link/value");
        let files = [
            ("one/a/value", "1"),
            ("one/b/value", "2"),
            ("one/a/other", "1"),
        ];
        let project = prepared(&script, ignored, &files);
        let link = project.root().join("one/link");
        // The first link leads to the directory through a second one.
        symlink("a", project.root().join("one/current")).unwrap();
        symlink("current", &link).unwrap();
        project.commit();
        project.collect("--full");
        assert!(project.selected().is_empty());

        // The script does not read the whole directory.
        project.write_input("one/a/other", "2");
        assert!(!project.selects_readers());
        project.write_input("one/a/other", "1");

        let retarget = |link: &str, target: &str| {
            let link = project.root().join(link);
            fs::remove_file(&link).unwrap();
            symlink(target, link).unwrap();
        };
        retarget("one/current", "b");
        assert!(project.selects_readers(), "{ignored}");
        retarget("one/current", "a");
        retarget("one/link", "b");
        assert!(project.selects_readers(), "{ignored}");

        // A refresh follows the new link.
        project.commit();
        project.collect("--diff");
        assert!(project.selected().is_empty());
        project.write_input("one/b/value", "3");
        assert!(project.selects_readers(), "{ignored}");
    }
}

// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies ADR-COLLECTION-INPUTS
#[test]
fn a_named_path_that_appears_or_changes_its_kind_selects_the_package_of_the_script() {
    let script = "fn main() {\n\
                      println!(\"cargo::rerun-if-changed=../one/flip.hidden\");\n\
                      let path = std::path::Path::new(\"../one/flip.hidden\");\n\
                      generate(if path.is_dir() { \"2\" } else { \"1\" });\n\
                  }\n";
    let project = collected(script, "*.hidden", &[]);
    let path = project.root().join("one/flip.hidden");
    assert!(project.selected().is_empty());

    fs::create_dir(&path).unwrap();
    assert_eq!(project.selected(), APP);
    assert_eq!(project.collect("--diff")["ran"], 3);
    assert!(project.selected().is_empty());

    fs::remove_dir(&path).unwrap();
    assert_eq!(project.selected(), APP);
    fs::write(&path, "").unwrap();
    assert_eq!(project.selected(), APP);
    fs::remove_file(&path).unwrap();
    symlink("src", &path).unwrap();
    assert_eq!(project.selected(), APP);
}

// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies REQ-INPUT-RULES
#[test]
fn only_none_silences_the_files_of_git_that_a_script_names() {
    let script = "fn main() {\n\
                      println!(\"cargo::rerun-if-changed=../.git/refs/heads\");\n\
                      generate(\"1\");\n\
                  }\n";
    let with_rule = |filterset: &str| {
        let manifest = format!(
            "[workspace]\nmembers = [\"app\", \"one\", \"user\"]\nresolver = \"3\"\n\n\
             [workspace.metadata.ripple]\nversion = 1\n\n\
             [[workspace.metadata.ripple.rule]]\npaths = [\".git/**\"]\n\
             filterset = \"{filterset}\"\n"
        );
        collected(script, "", &[("Cargo.toml", &manifest)])
    };
    let projects = [
        (collected(script, "", &[]), APP.to_vec()),
        (with_rule("none()"), vec![]),
        (with_rule("test(=reads)"), APP.to_vec()),
    ];
    for (project, expected) in projects {
        assert!(project.selected().is_empty());
        project.commit();
        assert_eq!(project.selected(), expected);
    }
}

/// A script that generates code from `KEY` and names it for Cargo.
const FROM_KEY: &str = "fn main() {
    println!(\"cargo::rerun-if-changed=build.rs\");
    println!(\"cargo::rerun-if-env-changed=KEY\");
    let key = std::env::var_os(\"KEY\");
    generate(&key.map_or(1, |key| key.len() + 2).to_string());
}
";

const KEY_INPUT: &str = "build-env:KEY";

impl Project {
    /// Set the variable for every later command. `None` removes it.
    fn set(&mut self, name: &str, value: Option<impl AsRef<OsStr>>) {
        match value {
            Some(value) => self
                .environment
                .insert(name.into(), value.as_ref().to_owned()),
            None => self.environment.remove(OsStr::new(name)),
        };
    }

    /// The names of the inputs that make the baseline incompatible. `status` and `select` agree.
    fn differing(&self) -> Vec<String> {
        let output = self.run(&["status", "--json"]);
        let status: Json = serde_json::from_slice(&output.stdout).unwrap();
        let names = |report: &Json| -> Vec<_> {
            let reasons = report["reasons"].as_array().into_iter().flatten();
            let names = reasons.map(|reason| reason["input"].as_str().unwrap().to_owned());
            names.collect()
        };
        let differing = names(&status);
        let fits = differing.is_empty();
        let state = if fits { "usable" } else { "incompatible" };
        assert_eq!(status["state"], state, "{status}");
        let output = self.run(&["select", "--json"]);
        let selection: Json = serde_json::from_slice(&output.stdout).unwrap();
        let answer = if fits { "tests" } else { "full-suite" };
        assert_eq!(selection["selection"], answer, "{selection}");
        differing
    }
}

// @mara verifies ADR-CONTEXT-INPUTS
// @mara verifies REQ-CONTEXT
#[test]
fn a_changed_variable_that_a_script_names_makes_the_baseline_incompatible() {
    let mut project = prepared(FROM_KEY, "", &[]);
    project.commit();
    let not_utf8 = OsStr::from_bytes(b"\xff");
    let other = OsStr::from_bytes(b"\xfe");
    let values = [None, Some(OsStr::new("")), Some(OsStr::new("a"))];
    let values = values.into_iter().chain([Some(not_utf8), Some(other)]);
    let values: Vec<_> = values.collect();
    // An unset variable differs from an empty one, whichever the baseline holds.
    for collected in &values[..2] {
        project.set("KEY", *collected);
        project.collect("--full");
        for value in &values {
            project.set("KEY", *value);
            let expected: &[_] = if value == collected {
                &[]
            } else {
                &[KEY_INPUT]
            };
            assert_eq!(project.differing(), expected, "{collected:?} {value:?}");
        }
        project.set("KEY", *collected);
        assert!(project.selected().is_empty());
    }
}

// @mara verifies ADR-CONTEXT-INPUTS
// @mara verifies REQ-CONTEXT
#[test]
fn a_variable_that_names_the_file_to_read_makes_the_baseline_incompatible() {
    let script = "fn main() {\n\
                      println!(\"cargo::rerun-if-env-changed=INPUT_NAME\");\n\
                      let name = std::env::var(\"INPUT_NAME\").unwrap();\n\
                      println!(\"cargo::rerun-if-changed={name}\");\n\
                      generate(&std::fs::read_to_string(&name).unwrap());\n\
                  }\n";
    let files = [("app/a.hidden", "1"), ("app/b.hidden", "2")];
    let mut project = prepared(script, "*.hidden", &files);
    project.commit();
    project.set("INPUT_NAME", Some("a.hidden"));
    project.collect("--full");
    assert!(project.selected().is_empty());

    project.set("INPUT_NAME", Some("b.hidden"));
    assert_eq!(project.differing(), ["build-env:INPUT_NAME"]);
}

/// Cargo itself says whether it sees another value: it then runs the script again.
// @mara verifies ADR-CONTEXT-INPUTS
#[test]
fn a_variable_counts_as_changed_whenever_cargo_runs_the_script_again() {
    const NAMES: [&str; 11] = [
        "KEY",
        "PLAIN",
        "FORCED",
        "RELATIVE",
        "FORCED_RELATIVE",
        // Cargo keeps the spelling of these.
        "lower",
        "A-B",
        "A.B",
        // Cargo sets it for the script only.
        "TARGET",
        // Ripple changes these for its own build.
        "LLVM_PROFILE_FILE",
        "RUSTC_WRAPPER",
    ];
    let named = NAMES.map(|name| format!("println!(\"cargo::rerun-if-env-changed={name}\");\n"));
    let script = format!("fn main() {{\n{}generate(\"1\");\n}}\n", named.concat());
    let configuration = "[env]\n\
                         PLAIN = \"1\"\n\
                         FORCED = { value = \"1\", force = true }\n\
                         RELATIVE = { value = \"a\", relative = true }\n\
                         FORCED_RELATIVE = { value = \"a\", relative = true, force = true }\n\
                         lower = { value = \"1\", force = true }\n\
                         A-B = { value = \"1\", force = true }\n\
                         \"A.B\" = { value = \"1\", force = true }\n";
    let mut project = prepared(&script, "", &[(".cargo/config.toml", configuration)]);
    project.commit();
    let wrapper = project.base.join("wrapper");
    fs::write(&wrapper, "#!/bin/sh\nexec \"$@\"\n").unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
    project.set("RUSTC_WRAPPER", Some(&wrapper));
    for name in ["TARGET", "LLVM_PROFILE_FILE"] {
        project.set(name, None::<&str>);
    }
    // These replace the entries and drop their `force`.
    for name in ["lower", "A-B", "A.B"] {
        project.set(&format!("CARGO_ENV_{name}"), Some("other"));
    }
    project.collect("--full");
    assert!(project.differing().is_empty());

    let build = |project: &Project| {
        let mut command = Command::new("cargo");
        command.args(["build", "-v", "-p", "app"]);
        let command = command.current_dir(project.root()).env_clear();
        let output = command.envs(&project.environment).output().unwrap();
        assert!(output.status.success(), "{output:?}");
        // The name has hyphens or underscores, depending on the version of Cargo.
        let printed = String::from_utf8(output.stderr).unwrap().replace('-', "_");
        printed.contains("/build_script_build`")
    };
    build(&project);
    let below_root = project.root().join("a").into_os_string().into_string();
    let below_root = below_root.unwrap();
    let mut runs_again = Vec::new();
    for (name, value) in [
        ("KEY", "1"),
        ("PLAIN", "1"),
        ("PLAIN", "2"),
        ("FORCED", "2"),
        ("RELATIVE", &below_root),
        // How Ripple writes the root elsewhere, but the script sees this text.
        ("RELATIVE", "<root>/a"),
        ("FORCED_RELATIVE", "<root>/a"),
        ("TARGET", "other"),
        ("lower", "2"),
        ("A-B", "2"),
        ("A.B", "2"),
        ("CARGO_ENV_KEY", "b"),
        ("CARGO_ENV_PLAIN", "b"),
        ("CARGO_ENV_FORCED", "b"),
        ("CARGO_ENV_lower", "b"),
        ("CARGO_ENV_A-B", "b"),
        ("CARGO_ENV_A.B", "b"),
    ] {
        let before = project.environment.get(OsStr::new(name)).cloned();
        project.set(name, Some(value));
        if build(&project) {
            runs_again.push(format!("{name}={value}"));
            assert!(!project.differing().is_empty(), "{name}={value}");
        }
        project.set(name, before);
        build(&project);
    }
    assert_eq!(
        runs_again,
        [
            "KEY=1",
            "PLAIN=2",
            "RELATIVE=<root>/a",
            "TARGET=other",
            "lower=2",
            "A-B=2",
            "A.B=2",
            "CARGO_ENV_PLAIN=b",
            "CARGO_ENV_FORCED=b",
            "CARGO_ENV_lower=b",
            "CARGO_ENV_A-B=b",
            "CARGO_ENV_A.B=b",
        ]
    );
}

/// `<root>` stands for the reported root in a stored value, and a script tells the two apart.
// @mara verifies ADR-CONTEXT-INPUTS
#[test]
fn the_text_of_the_placeholder_differs_from_a_path_below_the_root() {
    let entry = |value: &str| format!("[env]\nKEY = \"{value}\"\n");
    let files = [(".cargo/config.toml", &*entry("<root>/a"))];
    let mut project = prepared(FROM_KEY, "", &files);
    project.commit();
    project.collect("--full");
    let below_root = project.root().join("a").into_os_string().into_string();
    let below_root = below_root.unwrap();
    project.write_input(".cargo/config.toml", &entry(&below_root));
    assert!(!project.differing().is_empty());

    project.write_input(".cargo/config.toml", &entry("<root>/a"));
    for name in ["KEY", "CARGO_ENV_KEY"] {
        project.set(name, Some("<root>/a"));
        project.collect("--full");
        assert!(project.differing().is_empty());
        project.set(name, Some(&below_root));
        assert!(!project.differing().is_empty(), "{name}");
        project.set(name, None::<&str>);
    }
}

// @mara verifies ADR-CONTEXT-INPUTS
#[test]
fn a_relative_entry_that_a_script_names_agrees_in_two_checkouts() {
    let configuration = "[env]\nKEY = { value = \"a\", relative = true }\n";
    let mut project = prepared(FROM_KEY, "", &[(".cargo/config.toml", configuration)]);
    project.commit();
    let report = project.collect("--full");
    let baseline = report["baseline"].as_str().unwrap();
    let other = project.base.join("other");
    git(
        &project.base,
        &["clone", "-q", "ws", other.to_str().unwrap()],
    );
    fs::copy(project.root().join("Cargo.lock"), other.join("Cargo.lock")).unwrap();
    let state_in = |project: &Project, directory: &Path, baseline: &str| {
        let mut command = Command::new(RIPPLE);
        command.args(["ripple", "status", "--json", "--baseline", baseline]);
        let command = command.current_dir(directory).env_clear();
        let output = command.envs(&project.environment).output().unwrap();
        let status: Json = serde_json::from_slice(&output.stdout).unwrap();
        status["state"].as_str().unwrap().to_owned()
    };
    assert_eq!(state_in(&project, &other, baseline), "usable");
    // This path lies in the first checkout.
    project.set("KEY", Some(project.root().join("a")));
    assert_eq!(state_in(&project, &other, baseline), "incompatible");

    // So does the value of the process agree, if it lies below the root of each checkout.
    let report = project.collect("--full");
    let baseline = report["baseline"].as_str().unwrap();
    assert_eq!(state_in(&project, &project.root(), baseline), "usable");
    project.set("KEY", Some(other.join("a")));
    assert_eq!(state_in(&project, &other, baseline), "usable");
}

/// Cargo reads `CARGO_ENV_<name>` in place of an entry of the `[env]` table, without `force`.
// @mara verifies ADR-CONTEXT-INPUTS
#[test]
fn a_variable_in_place_of_an_entry_hides_no_change() {
    for (name, entry, before, after) in [
        ("KEY", "\"1\"", None, "1"),
        ("KEY", "{ value = \"1\", force = true }", Some("a"), "b"),
        // Cargo keeps the spelling of the key.
        ("lower", "{ value = \"1\", force = true }", Some("a"), "b"),
        ("A-B", "{ value = \"1\", force = true }", Some("a"), "b"),
        ("A.B", "{ value = \"1\", force = true }", Some("a"), "b"),
    ] {
        let configuration = format!("[env]\n\"{name}\" = {entry}\n");
        let script = FROM_KEY.replace("=KEY", &format!("={name}"));
        let script = script.replace("\"KEY", &format!("\"{name}"));
        let mut project = prepared(&script, "", &[(".cargo/config.toml", &configuration)]);
        project.commit();
        project.set(&format!("CARGO_ENV_{name}"), Some("other"));
        project.set(name, before);
        project.collect("--full");
        assert!(project.differing().is_empty());
        project.set(name, Some(after));
        assert_eq!(project.differing(), [format!("build-env:{name}")]);

        // Cargo takes this one for unset, so a refresh would keep the evidence.
        project.set(name, Some(OsStr::from_bytes(b"\xff")));
        let output = project.run(&["collect", "--diff", "--json"]);
        let report: Json = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["cause"], "unknown-inputs", "{name}: {report}");
    }
}

/// The text form of a value that is not UTF-8 is also the text of another value.
// @mara verifies ADR-CONTEXT-INPUTS
#[test]
fn a_replacement_that_is_not_utf8_differs_from_its_text_form() {
    let files = [(".cargo/config.toml", "[env]\nKEY = \"1\"\n")];
    let mut project = prepared(FROM_KEY, "", &files);
    project.commit();
    project.set("CARGO_ENV_KEY", Some(OsStr::from_bytes(b"\xff")));
    project.collect("--full");
    assert!(project.differing().is_empty());
    project.set("CARGO_ENV_KEY", Some("\"\\xFF\""));
    assert_eq!(project.differing(), ["cargo-configuration"]);
}

/// Cargo takes such a value for an unset variable, so it reuses what the script made without one,
/// and the other way round.
// @mara verifies ADR-CONTEXT-INPUTS
// @mara verifies REQ-PUBLISH-BASELINE
#[test]
fn no_evidence_is_collected_under_a_value_that_is_not_utf8() {
    let app = "include!(concat!(env!(\"OUT_DIR\"), \"/made.rs\"));\n\
               #[test] fn reads() {\n\
                   std::fs::write(\"../target/ran\", \"\").unwrap();\n\
                   assert_eq!(KEY, 1);\n\
               }\n";
    let mut project = prepared(FROM_KEY, "", &[("app/src/lib.rs", app)]);
    project.commit();
    let ran = project.root().join("target/ran");
    let not_utf8 = OsStr::from_bytes(b"\xff");
    // Returns the private build directory.
    let refused = |project: &Project, mode: &str, previous: &str| {
        let output = project.run(&["collect", mode, "--json"]);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let report: Json = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["cause"], "unknown-inputs", "{report}");
        let failure = &report["failure"];
        assert_eq!(failure["previous_baseline"], previous, "{report}");
        assert!(failure["reason"].as_str().unwrap().contains("`KEY`"));
        assert!(!ran.exists());
        let [build] = &builds(project)[..] else {
            panic!("more than one build directory");
        };
        let recovery = failure["recovery"].as_str().unwrap();
        assert!(recovery.contains(build.to_str().unwrap()), "{recovery}");
        build.clone()
    };
    project.set("KEY", Some(not_utf8));
    let build = refused(&project, "--full", "absent");

    // The script ran for the refused collection. Its code would fail the test here.
    fs::remove_dir_all(build).unwrap();
    project.set("KEY", None::<&str>);
    let report = project.collect("--full");
    let baseline = report["baseline"].as_str().unwrap();
    let stored = fs::read(baseline).unwrap();
    fs::remove_file(&ran).unwrap();

    project.set("KEY", Some(not_utf8));
    assert_eq!(project.differing(), [KEY_INPUT]);
    let output = project.run(&["run", "--json"]);
    let report: Json = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["selection"], "full-suite", "{report}");
    fs::remove_file(&ran).unwrap();
    for mode in ["--diff", "--full"] {
        refused(&project, mode, "intact");
        assert!(fs::read(baseline).unwrap() == stored);
    }
    project.set("KEY", None::<&str>);
    assert!(project.selected().is_empty());

    // Ripple does not work out that the script sees the entry here.
    let configuration = "[env]\nKEY = { value = \"\", force = true }\n";
    project.write_input(".cargo/config.toml", configuration);
    project.commit();
    project.set("KEY", Some(not_utf8));
    refused(&project, "--full", "intact");
}

/// The private directories that hold instrumented builds.
fn builds(project: &Project) -> Vec<PathBuf> {
    let entries = fs::read_dir(project.root().join("target/ripple")).unwrap();
    let builds = entries.map(|entry| entry.unwrap().path()).filter(|path| {
        let name = path.file_name().unwrap().to_str().unwrap();
        name.starts_with("build-")
    });
    builds.collect()
}

// @mara verifies ADR-CONTEXT-INPUTS
#[test]
fn a_variable_that_no_script_names_changes_nothing_if_it_is_not_utf8() {
    let mut project = prepared(FROM_KEY, "", &[]);
    project.commit();
    project.collect("--full");
    let before = builds(&project);
    project.set("UNRELATED", Some(OsStr::from_bytes(b"\xff")));
    assert!(project.differing().is_empty());
    assert!(project.selected().is_empty());
    project.collect("--full");
    assert_eq!(builds(&project), before);
    project.set("UNRELATED", None::<&str>);
    assert!(project.differing().is_empty());
}

/// Cargo passes both to the scripts as they are, although the names end like those of programs.
// @mara verifies ADR-CONTEXT-INPUTS
#[test]
fn a_name_that_ends_like_a_program_setting_holds_no_path() {
    let mut unnoticed = Vec::new();
    for (name, before) in [("APP_LINKER", "sub/tool"), ("APP_RUNNER", "sub/tool arg")] {
        let script = FROM_KEY.replace("\"KEY", &format!("\"{name}"));
        let script = script.replace("=KEY", &format!("={name}"));
        let entry = format!("[env]\n{name} = \"original\"\n");
        let mut project = prepared(&script, "", &[(".cargo/config.toml", &entry)]);
        project.commit();
        let after = format!("{}/{before}", project.root().display());
        let replacement = format!("CARGO_ENV_{name}");
        project.set(&replacement, Some(before));
        project.collect("--full");
        assert!(project.differing().is_empty());
        project.set(&replacement, Some(&after));
        if project.differing().is_empty() {
            unnoticed.push(replacement.clone());
        }
        project.set(&replacement, None::<&str>);

        // An entry for a `links` name passes its fields on to the dependents of that package.
        let field = if name == "APP_LINKER" {
            "linker"
        } else {
            "runner"
        };
        let table = |value: &str| format!("[target.any.native]\n{field} = \"{value}\"\n");
        project.write_input(".cargo/config.toml", &table(before));
        project.commit();
        project.collect("--full");
        assert!(project.differing().is_empty());
        project.write_input(".cargo/config.toml", &table(&after));
        if project.differing().is_empty() {
            unnoticed.push(format!("target.any.native.{field}"));
        }
    }
    assert!(unnoticed.is_empty(), "{unnoticed:?}");
}

// @mara verifies ADR-CONTEXT-INPUTS
// @mara verifies REQ-DIFF-COLLECTION
#[test]
fn a_refresh_records_the_variables_that_the_scripts_name_now() {
    let mut project = prepared(FROM_KEY, "", &[]);
    project.commit();
    project.collect("--full");

    // Cargo does not run the script again here.
    project.write_input(
        "one/src/lib.rs",
        &ONE.replace("value() > 0", "value() > 0u8"),
    );
    project.commit();
    project.collect("--diff");
    project.set("KEY", Some("a"));
    assert_eq!(project.differing(), [KEY_INPUT]);

    let report = project.collect("--diff");
    assert_eq!(report["reasons"][0]["input"], KEY_INPUT, "{report}");
    assert!(project.differing().is_empty());

    let script = format!("{FROM_KEY}{GENERATE}").replace("=KEY", "=OTHER");
    project.write_input("app/build.rs", &script);
    project.commit();
    project.collect("--diff");
    project.set("KEY", None::<&str>);
    assert!(project.differing().is_empty());
    project.set("OTHER", Some(""));
    assert_eq!(project.differing(), ["build-env:OTHER"]);
}

// @mara verifies ADR-CONTEXT-INPUTS
#[test]
fn the_value_of_a_variable_that_a_script_names_stays_secret() {
    const SECRETS: [&str; 2] = ["first-secret-4711", "second-secret-4711"];
    let mut project = prepared(FROM_KEY, "", &[]);
    project.commit();
    let mut printed = Vec::new();
    let mut run = |project: &Project, args: &[&str]| {
        let output = project.run(args);
        assert!(matches!(output.status.code(), Some(0 | 4)), "{output:?}");
        printed.extend([output.stdout, output.stderr].concat());
    };
    project.set("KEY", Some(SECRETS[0]));
    run(&project, &["collect", "--full"]);
    project.set("KEY", Some(SECRETS[1]));
    for command in ["status", "select"] {
        run(&project, &[command]);
        run(&project, &[command, "--json"]);
    }
    run(&project, &["collect", "--diff"]);
    let baseline = project.report()["baseline"].as_str().unwrap().to_owned();
    printed.extend(fs::read(baseline).unwrap());
    let holds = |text: &str| {
        let mut parts = printed.windows(text.len());
        parts.any(|part| part == text.as_bytes())
    };
    assert!(holds(KEY_INPUT));
    assert!(SECRETS.iter().all(|secret| !holds(secret)));
}
