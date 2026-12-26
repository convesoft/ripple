//! What a change to a file that a build script reads selects, through the real Cargo and nextest.
//! `app` includes the code that its script generates, `user` depends on `app`, and `one` stands
//! alone.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;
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
fn a_rule_decides_for_the_files_of_git_that_a_script_names() {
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
        (with_rule("test(=reads)"), vec!["app reads"]),
    ];
    for (project, expected) in projects {
        assert!(project.selected().is_empty());
        project.commit();
        assert_eq!(project.selected(), expected);
    }
}
