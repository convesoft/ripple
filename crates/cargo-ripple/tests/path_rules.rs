//! Applies path rules to real changes and a real nextest inventory.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::Command;

use cargo_ripple::config::{ConfigError, Configuration, RuleMatch};
use cargo_ripple::items::SourcePath;
use cargo_ripple::items::workspace::WorkspaceSnapshot;
use cargo_ripple::nextest::{DiscoveryError, Nextest, TestSuite};
use tempfile::TempDir;

const RULES: &str = r#"
[workspace.metadata.ripple]
version = 1

[[workspace.metadata.ripple.rule]]
paths = ["web/**", "scripts/*wasm*"]
filterset = "binary(host)"

[[workspace.metadata.ripple.rule]]
paths = ["assets/**", "rust/cli/src/**"]
filterset = "binary_id(=cli::signals) & test(/^interrupt::/)"

[[workspace.metadata.ripple.rule]]
paths = ["*.js"]
filterset = "test(=page) + test(=starts)"
"#;

fn write(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn git(directory: &Path, arguments: &[&str]) {
    let output = Command::new("git")
        .arg("-C")
        .arg(directory)
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args(arguments)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
}

/// A repository with the Cargo workspace in `rust/` and browser files next to it. The `quick`
/// profile excludes the `host` binary.
fn repository(rules: &str) -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "web/app.js", "start();\n");
    write(root, "scripts/build-wasm.sh", "true\n");
    write(root, "notes.txt", "1\n");
    write(
        root,
        "rust/Cargo.toml",
        &format!("[workspace]\nresolver = \"3\"\nmembers = [\"cli\", \"core\"]\n{rules}"),
    );
    write(
        root,
        "rust/.config/nextest.toml",
        "[profile.quick]\ndefault-filter = \"not binary(host)\"\n",
    );
    for package in ["cli", "core"] {
        write(
            root,
            &format!("rust/{package}/Cargo.toml"),
            &format!("[package]\nname = \"{package}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n"),
        );
        write(root, &format!("rust/{package}/src/lib.rs"), "");
    }
    write(
        root,
        "rust/cli/tests/host.rs",
        "#[test] fn page() {}\n#[test] fn worker() {}\n#[test] #[ignore] fn slow() {}\n",
    );
    write(
        root,
        "rust/cli/tests/signals.rs",
        "#[test] fn starts() {}\nmod interrupt { #[test] fn early() {} #[test] fn late() {} }\n",
    );
    // The same names in another package must not match a rule for `cli`.
    write(
        root,
        "rust/core/tests/signals.rs",
        "mod interrupt { #[test] fn early() {} }\n",
    );
    write(root, ".gitignore", "target/\n");
    git(root, &["init", "-q"]);
    git(root, &["add", "."]);
    git(root, &["commit", "-qm", "base"]);
    dir
}

fn nextest(directory: &Path, common_args: &[&str], filter_args: &[&str]) -> Nextest {
    // The outer nextest and Cargo describe this package in the inherited environment.
    let inherited = std::env::vars_os().filter_map(|(name, _)| {
        let text = name.to_string_lossy();
        let describes_this_run = text.starts_with("NEXTEST") || text.starts_with("CARGO_");
        (describes_this_run && text != "CARGO_HOME").then_some((name, None))
    });
    let mut environment: BTreeMap<_, _> = inherited.collect();
    environment.insert(
        "CARGO_TARGET_DIR".into(),
        Some(directory.join("target").into()),
    );
    Nextest {
        working_directory: directory.into(),
        environment,
        common_args: common_args.iter().map(Into::into).collect(),
        filter_args: filter_args.iter().map(Into::into).collect(),
    }
}

/// Read the rules and list the tests of the workspace in `rust/`.
fn discover(
    dir: &TempDir,
    common_args: &[&str],
    filter_args: &[&str],
) -> (Configuration, TestSuite) {
    let nextest = nextest(&dir.path().join("rust"), common_args, filter_args);
    let configuration = Configuration::read(&nextest).unwrap();
    (configuration, nextest.discover().unwrap())
}

fn paths(paths: &[&str]) -> BTreeSet<SourcePath> {
    paths
        .iter()
        .map(|path| SourcePath::new(path).unwrap())
        .collect()
}

fn names(found: &RuleMatch) -> Vec<String> {
    found.tests.iter().map(ToString::to_string).collect()
}

const HOST: [&str; 2] = ["cli::host page", "cli::host worker"];
const INTERRUPTS: [&str; 2] = [
    "cli::signals interrupt::early",
    "cli::signals interrupt::late",
];

// @mara verifies REQ-INPUT-RULES
// @mara verifies REQ-PATH-BASE
// @mara verifies ADR-CARGO-METADATA
#[test]
fn both_sides_of_a_rename_select_a_binary_and_named_tests_in_a_nested_workspace() {
    let dir = repository(RULES);
    let root = dir.path();
    let (configuration, suite) = discover(&dir, &[], &[]);
    let workspace = root.join("rust");
    let before = WorkspaceSnapshot::capture(&workspace, None).unwrap();

    fs::create_dir(root.join("assets")).unwrap();
    fs::rename(root.join("web/app.js"), root.join("assets/app.js")).unwrap();
    write(root, "notes.txt", "2\n");
    let after = WorkspaceSnapshot::capture(&workspace, Some(&before)).unwrap();
    let changes = before.changes_to(&after).unwrap();

    let matches = configuration.matches(&suite, changes.keys()).unwrap();
    let [old, new, both] = &matches[..] else {
        panic!("{matches:?}")
    };
    assert_eq!((old.rule, new.rule, both.rule), (0, 1, 2));
    assert_eq!(old.paths, paths(&["web/app.js"]));
    assert_eq!(names(old), HOST);
    assert_eq!(new.paths, paths(&["assets/app.js"]));
    assert_eq!(names(new), INTERRUPTS);
    // `*` crosses directories.
    assert_eq!(both.paths, paths(&["assets/app.js", "web/app.js"]));
    assert_eq!(names(both), ["cli::host page", "cli::signals starts"]);

    // Two rules select `page`. The plan has it once, and nextest runs every case of the plan.
    let plan = suite.plan(matches.iter().flat_map(|found| &found.tests));
    let planned: Vec<_> = plan.tests().iter().map(ToString::to_string).collect();
    assert_eq!(
        planned,
        [&HOST[..], &INTERRUPTS, &["cli::signals starts"]].concat()
    );
    let output = plan.run_command().output().unwrap();
    let report = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{report}");
    assert!(report.contains("5 tests run: 5 passed"), "{report}");
}

// @mara verifies REQ-INPUT-RULES
#[test]
fn rules_match_paths_from_the_repository_root() {
    let dir = repository(RULES);
    let (configuration, suite) = discover(&dir, &[], &[]);
    let matching = |path: &str| -> Vec<usize> {
        let matches = configuration.matches(&suite, &paths(&[path])).unwrap();
        matches.iter().map(|found| found.rule).collect()
    };
    assert_eq!(matching("scripts/build-wasm.sh"), [0]);
    assert_eq!(matching("rust/cli/src/lib.rs"), [1]);
    // The same path relative to the Cargo workspace names another file.
    assert_eq!(matching("cli/src/lib.rs"), [0; 0]);
    assert_eq!(matching("rust/web/index.html"), [0; 0]);
    assert_eq!(matching("notes.txt"), [0; 0]);
}

// @mara verifies REQ-INPUT-RULES
#[test]
fn a_glob_matches_every_path_that_it_describes() {
    // Each glob, a path that it describes, and one that it does not.
    let cases = [
        ("web/?.js", "web/e.js", "web/ee.js"),
        ("web/?.js", "web/é.js", "web/éé.js"),
        ("web/?.js", "web/🦀.js", "web/.js"),
        ("web/?.js", "web/\n.js", "web/e.ts"),
        ("web?x", "web/x", "web/é"),
        ("web/[é].js", "web/é.js", "web/è.js"),
        ("web/[à-ý]*.js", "web/élan.js", "web/elan.js"),
        ("web/[!a].js", "web/é.js", "web/a.js"),
        ("web/[]é].js", "web/].js", "web/[.js"),
        ("web/é.js", "web/é.js", "web/e.js"),
        (r"web/\?é\\x41.js", r"web/?é\x41.js", "web/eéA.js"),
        ("web/**/*.js", "web/é.js", "web/é.ts"),
        ("**/é.js", "a/b/é.js", "a/bé.js"),
        ("**", "é", ""),
        ("{web,scripts}/**", "scripts/load.ts", "docs/load.ts"),
        ("web/{**,x}", "web/a/b.js", "docs/x"),
        ("{**,x}", "a/b.js", ""),
        ("web/app{,.min}.js", "web/app.js", "web/app.max.js"),
        ("web/app{,.min}.js", "web/app.min.js", "web/app"),
        ("web/{a,{?,cd}/x}.js", "web/é/x.js", "web/cd.js"),
        ("web/{[,}],b}.js", "web/}.js", "web/[.js"),
        (r"web/{a\,b,c}.js", "web/a,b.js", "web/a.js"),
        ("web/.{github,.a}/**", "web/..a/x", "web/github/x"),
        (r"\!web/*", "!web/x", "web/x"),
    ];
    let rules: String = cases
        .iter()
        .map(|(glob, ..)| {
            format!("[[workspace.metadata.ripple.rule]]\npaths = ['{glob}']\nfilterset = 'all()'\n")
        })
        .collect();
    let dir = repository(&format!(
        "[workspace.metadata.ripple]\nversion = 1\n{rules}"
    ));
    let (configuration, suite) = discover(&dir, &[], &["-E", "test(=page)"]);
    // A name that is not UTF-8 still has characters for `?` and `*` to match.
    let bytes = SourcePath::new(OsStr::from_bytes(b"web/\xff.js")).unwrap();
    let changed: BTreeSet<_> = cases
        .iter()
        .flat_map(|(_, described, other)| [described, other])
        .filter_map(SourcePath::new)
        .chain([bytes.clone()])
        .collect();
    let matches = configuration.matches(&suite, &changed).unwrap();
    assert_eq!(matches.len(), cases.len(), "{matches:?}");
    for (found, (glob, described, other)) in matches.iter().zip(cases) {
        let matched = |path: &str| SourcePath::new(path).is_some_and(|p| found.paths.contains(&p));
        assert!(matched(described), "{glob} misses {described}");
        assert!(!matched(other), "{glob} matches {other}");
        if ["web/?.js", "web/[!a].js", "web/**/*.js"].contains(&glob) {
            assert!(found.paths.contains(&bytes), "{glob}");
        }
    }
}

// @mara verifies REQ-INPUT-RULES
#[test]
fn a_glob_with_a_part_that_matches_no_path_is_an_error() {
    let cases = [
        ("{web/,scripts/}", "Write `web/**`"),
        ("{./web/**,./scripts/**}", "`./web/**`"),
        // One alternative that works must not hide another that does not.
        ("{scripts/**,web/}", "Write `web/**`"),
        ("{a,{b,../c}}/**", "`../c/**`"),
        ("{web,docs}{/**,/}", "Write `web/**`"),
        ("{web/**,!web/old/**}", "cannot exclude"),
        ("{,web/**}", "relative to"),
        ("{}", "relative to"),
        ("web/{/a,b}", "`web//a`"),
        // Other ways to write the same parts.
        (r"\./web/**", "relative to"),
        ("[.]/web/**", "relative to"),
        ("web/[.][.]/x", "relative to"),
        ("web/.[.]/x", "relative to"),
        ("web[/]", "relative to"),
        ("[/]web/**", "relative to"),
        (r"web/\/x", "relative to"),
        ("web/[./]/x", "relative to"),
        ("/", "relative to"),
        ("web/**/", "Write `web/**/**`"),
        // These names cover only ASCII.
        ("web/[[:alpha:]].js", "covers only ASCII"),
        ("web/{a,[![:digit:]_]}.js", "covers only ASCII"),
        ("{a,b,c,d}{a,b,c,d}{a,b,c,d}{a,b,c,d}{a,b,c,d}", "Split it"),
    ];
    for (glob, expected) in cases {
        let table = format!(
            "[workspace.metadata.ripple]\nversion = 1\n\
             rule = [{{ paths = ['web/**', '{glob}'], filterset = 'a' }}]\n"
        );
        let (field, problem) = problem(read(&["a"], &table, ""));
        assert_eq!(field, "workspace.metadata.ripple.rule[0].paths[1]");
        assert!(problem.contains(&format!("`{glob}`")), "{problem}");
        assert!(problem.contains(expected), "{glob}: {problem}");
    }
}

// @mara verifies REQ-INPUT-RULES
// @mara verifies REQ-TEST-SCOPE
#[test]
fn a_rule_stays_within_the_requested_suite() {
    let dir = repository(RULES);
    let changed = paths(&["web/index.html"]);
    let requests: [(&[&str], &[&str], &[&str]); 7] = [
        (&[], &[], &HOST),
        (&[], &["--run-ignored", "only"], &["cli::host slow"]),
        (&[], &["-E", "test(=page)"], &["cli::host page"]),
        (&[], &["--", "worker"], &["cli::host worker"]),
        (&["-P", "quick"], &[], &[]),
        // The rule names a binary that these requests do not build.
        (&["-p", "core"], &[], &[]),
        (&["--test", "signals"], &[], &[]),
    ];
    for (common, filters, expected) in requests {
        let (configuration, suite) = discover(&dir, common, filters);
        let matches = configuration.matches(&suite, &changed).unwrap();
        assert_eq!(matches.len(), 1);
        assert_eq!(names(&matches[0]), expected, "{common:?} {filters:?}");
    }
}

// @mara verifies REQ-INPUT-RULES
#[test]
fn a_filterset_that_nextest_rejects_is_an_error() {
    let dir = repository(&RULES.replace("binary(host)", "binary(hots)"));
    let (configuration, suite) = discover(&dir, &[], &[]);

    let error = configuration
        .matches(&suite, &paths(&["web/app.js"]))
        .unwrap_err();
    assert_eq!(error.field, "workspace.metadata.ripple.rule[0].filterset");
    assert!(matches!(error.source, DiscoveryError::Failed { .. }));
    let message = error.to_string();
    for part in [&error.field, "`binary(hots)`", "no binary names matched"] {
        assert!(message.contains(part), "{message}");
    }

    let other = configuration.matches(&suite, &paths(&["rust/cli/src/lib.rs"]));
    assert_eq!(names(&other.unwrap()[0]), INTERRUPTS);
}

/// Read the configuration of a virtual workspace with these members, or of a single package.
fn read(members: &[&str], tables: &str, member_tables: &str) -> Result<Configuration, ConfigError> {
    let dir = tempfile::tempdir().unwrap();
    let package = |name: &str, tables: &str| {
        format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n{tables}")
    };
    if members.is_empty() {
        write(dir.path(), "Cargo.toml", &package("single", tables));
        write(dir.path(), "src/lib.rs", "");
    } else {
        let manifest = format!("[workspace]\nresolver = \"3\"\nmembers = {members:?}\n{tables}");
        write(dir.path(), "Cargo.toml", &manifest);
    }
    for name in members {
        let manifest = package(name, member_tables);
        write(dir.path(), &format!("{name}/Cargo.toml"), &manifest);
        write(dir.path(), &format!("{name}/src/lib.rs"), "");
    }
    Configuration::read(&nextest(dir.path(), &[], &[]))
}

fn problem(result: Result<Configuration, ConfigError>) -> (String, String) {
    match result {
        Err(ConfigError::Invalid { field, problem, .. }) => (field, problem),
        other => panic!("{other:?}"),
    }
}

// @mara verifies ADR-CARGO-METADATA
#[test]
fn the_table_belongs_to_the_workspace_or_its_only_crate() {
    let table = |scope: &str| {
        format!(
            "[{scope}.metadata.ripple]\nversion = 1\n[[{scope}.metadata.ripple.rule]]\n\
             paths = [\"web/**\"]\nfilterset = \"all()\"\n"
        )
    };
    let (shared, own) = (table("workspace"), table("package"));

    assert!(read(&["a", "b"], "", "").unwrap().rules.is_empty());
    let field = |found: Configuration| found.rules[0].field.clone();
    assert_eq!(
        field(read(&["a", "b"], &shared, "").unwrap()),
        "workspace.metadata.ripple.rule[0]"
    );
    for single in [read(&[], &own, ""), read(&["a"], "", &own)] {
        assert_eq!(field(single.unwrap()), "package.metadata.ripple.rule[0]");
    }

    // Ignoring one of the tables would drop its rules.
    for misplaced in [read(&["a", "b"], "", &own), read(&["a"], &shared, &own)] {
        let (field, problem) = problem(misplaced);
        assert_eq!(field, "package.metadata.ripple");
        assert!(problem.contains("Move its content"), "{problem}");
    }
}

// @mara verifies REQ-INPUT-RULES
// @mara verifies REQ-FORMAT-VERSIONS
// @mara verifies ADR-CARGO-METADATA
#[test]
fn an_invalid_table_names_the_field_and_the_correction() {
    let rule = |fields: &str| format!("version = 1\nrule = [{{ {fields} }}]");
    let glob = |glob: &str| rule(&format!("paths = [\"web/**\", '{glob}'], filterset = 'a'"));
    let cases = [
        ("".into(), "version", "Add `version = 1`"),
        // An unsupported version comes before fields that only it knows.
        ("version = 2\nnew = 1".into(), "version", "reads version 1"),
        ("version = '1'".into(), "version", "write `version = 1`"),
        ("version = 1\nrules = []".into(), "rules", "`rule`"),
        (
            "version = 1\nrule = { paths = [] }".into(),
            "rule",
            "Write `[[workspace.metadata.ripple.rule]]`",
        ),
        ("version = 1\nrule = [1]".into(), "rule[0]", "Write a table"),
        (
            rule("globs = ['a'], filterset = 'a'"),
            "rule[0].globs",
            "use one of `paths`, `filterset`",
        ),
        (rule("filterset = 'a'"), "rule[0].paths", "is missing"),
        (
            rule("paths = 'a', filterset = 'a'"),
            "rule[0].paths",
            "Write a list of globs",
        ),
        (
            rule("paths = [], filterset = 'a'"),
            "rule[0].paths",
            "Write a list of globs",
        ),
        (
            rule("paths = ['a', 1], filterset = 'a'"),
            "rule[0].paths[1]",
            "in quotes",
        ),
        (rule("paths = ['a']"), "rule[0].filterset", "is missing"),
        (
            rule("paths = ['a'], filterset = ['a']"),
            "rule[0].filterset",
            "Write a nextest filterset",
        ),
        (glob("web/{a"), "rule[0].paths[1]", "Correct the pattern"),
        (glob("web/"), "rule[0].paths[1]", "Write `web/**`"),
        (glob("/web/**"), "rule[0].paths[1]", "relative to"),
        (glob("./web/**"), "rule[0].paths[1]", "relative to"),
        (glob("../web/**"), "rule[0].paths[1]", "relative to"),
        (glob(""), "rule[0].paths[1]", "relative to"),
        (glob("!web/old/**"), "rule[0].paths[1]", "cannot exclude"),
    ];
    for (table, field, correction) in cases {
        let table = format!("[workspace.metadata.ripple]\n{table}\n");
        let error = read(&["a"], &table, "").unwrap_err();
        let message = error.to_string();
        let (found, problem) = problem(Err(error));
        assert_eq!(found, format!("workspace.metadata.ripple.{field}"));
        assert!(problem.contains(correction), "{table}{problem}");
        assert!(
            message.contains("Cargo.toml: `workspace.metadata"),
            "{message}"
        );
    }
}
