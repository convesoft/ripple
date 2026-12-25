//! Compares discovery and planned runs with the installed cargo-nextest.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::process::{Command, Output};

use cargo_ripple::PackageName;
use cargo_ripple::nextest::{DiscoveryError, Nextest, Presence, TestBinaryId, TestId, TestPlan};
use tempfile::TempDir;

const CASES: &str = "#[test] fn read() {}
#[test] fn rename() {}
#[test] #[ignore] fn slow() {}
";

/// Two packages repeat the test names `read`, `rename`, and `slow`. The `quick` profile excludes
/// the `perf` binary.
fn workspace() -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    let write = |path: &str, content: &str| {
        let path = dir.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    };
    write(
        "Cargo.toml",
        "[workspace]\nresolver = \"3\"\nmembers = [\"first\", \"second\"]\n",
    );
    write(
        ".config/nextest.toml",
        &format!(
            "[profile.default.junit]\npath = {:?}\n[profile.quick]\ndefault-filter = \"not binary(perf)\"\n",
            dir.path().join("junit.xml")
        ),
    );
    for package in ["first", "second"] {
        write(
            &format!("{package}/Cargo.toml"),
            &format!("[package]\nname = \"{package}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n"),
        );
        write(&format!("{package}/src/lib.rs"), CASES);
        write(&format!("{package}/tests/cases.rs"), CASES);
    }
    write("first/src/main.rs", "fn main() {}\n#[test] fn read() {}\n");
    write("second/tests/perf.rs", "#[test] fn read() {}\n");
    dir
}

fn nextest(dir: &TempDir, common_args: &[&str], filter_args: &[&str]) -> Nextest {
    // The outer nextest and Cargo describe this package in the inherited environment.
    let inherited = std::env::vars_os().filter_map(|(name, _)| {
        let text = name.to_string_lossy();
        let describes_this_run = text.starts_with("NEXTEST") || text.starts_with("CARGO_");
        (describes_this_run && text != "CARGO_HOME").then_some((name, None))
    });
    let mut environment: BTreeMap<_, _> = inherited.collect();
    environment.insert(
        "CARGO_TARGET_DIR".into(),
        Some(dir.path().join("build").into()),
    );
    Nextest {
        working_directory: dir.path().into(),
        environment,
        common_args: common_args.iter().map(Into::into).collect(),
        filter_args: filter_args.iter().map(Into::into).collect(),
    }
}

/// The user's own nextest command, without Ripple's restriction.
fn direct(nextest: &Nextest, subcommand: &str, args: &[&str]) -> Command {
    let mut command = Command::new("cargo");
    command.current_dir(&nextest.working_directory);
    for (name, value) in &nextest.environment {
        match value {
            Some(value) => command.env(name, value),
            None => command.env_remove(name),
        };
    }
    command
        .args(["nextest", subcommand])
        .args(&nextest.common_args)
        .args(args)
        .args(&nextest.filter_args);
    command
}

/// Ripple's command for the plan. A long plan also gets a file in `dir`.
fn planned(dir: &TempDir, plan: &TestPlan<'_>) -> Command {
    let config = plan.nextest_config(dir.path()).unwrap();
    plan.run_command(&config, dir.path()).unwrap()
}

/// Run nextest and read the tests that passed from its JUnit report, as `<binary ID>$<test name>`.
fn executed(dir: &TempDir, mut command: Command) -> BTreeSet<String> {
    let report = dir.path().join("junit.xml");
    let output = command.output().unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    let xml = fs::read_to_string(&report).unwrap();
    fs::remove_file(report).unwrap();

    let name = |tag: &str| {
        let (_, value) = tag.split_once(" name=\"").unwrap();
        value.split_once('"').unwrap().0.to_owned()
    };
    let mut passed = BTreeSet::new();
    for suite in xml.split("<testsuite ").skip(1) {
        let binary = name(&format!(" {suite}"));
        for case in suite.split("<testcase").skip(1) {
            let test = format!("{binary}${}", name(case));
            assert!(passed.insert(test), "a test ran twice: {case}");
        }
    }
    passed
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn test(package: &str, binary: &str, name: &str) -> TestId {
    TestId {
        binary: TestBinaryId {
            package: PackageName(package.into()),
            nextest_id: binary.into(),
        },
        name: name.into(),
    }
}

fn names<'a>(tests: impl IntoIterator<Item = &'a TestId>) -> BTreeSet<String> {
    tests
        .into_iter()
        .map(|test| format!("{}${}", test.binary.nextest_id, test.name))
        .collect()
}

// @mara verifies REQ-TEST-SCOPE
#[test]
fn eligible_tests_and_their_plan_match_direct_nextest_runs() {
    let dir = workspace();
    // Common arguments, filter arguments, and the number of tests nextest should run.
    let requests: [(&[&str], &[&str], usize); 12] = [
        (&[], &[], 10),
        (&["-P", "quick"], &[], 9),
        (&["-P", "quick"], &["--ignore-default-filter"], 10),
        (&["-p", "first"], &[], 5),
        (&["--lib"], &[], 4),
        (&["--test", "cases"], &["read"], 2),
        (&[], &["--run-ignored", "only"], 4),
        (&["-P", "quick"], &["--run-ignored", "all"], 13),
        (
            &["-P", "quick"],
            &["-E", "test(=read)", "-E", "package(first)"],
            7,
        ),
        (&[], &["-E", "binary(cases) - test(=read)"], 2),
        (&[], &["--", "--skip", "read", "--include-ignored"], 8),
        (
            &[],
            &["--partition", "count:1/2", "-E", "package(first)"],
            3,
        ),
    ];
    for (common, filters, count) in requests {
        let nextest = nextest(&dir, common, filters);
        let suite = nextest.discover().unwrap();
        let expected = executed(&dir, direct(&nextest, "run", &[]));
        assert_eq!(expected.len(), count, "{common:?} {filters:?}");
        assert_eq!(names(suite.eligible()), expected, "{common:?} {filters:?}");

        let planned = planned(&dir, &suite.plan(suite.eligible()));
        assert_eq!(executed(&dir, planned), expected, "{common:?} {filters:?}");
    }
}

// @mara verifies ADR-EXACT-EXECUTION
#[test]
fn a_plan_runs_only_its_eligible_identities() {
    let dir = workspace();
    let suite = nextest(
        &dir,
        &["-P", "quick"],
        &[
            "-E",
            "test(=read)",
            "-E",
            "test(=slow)",
            "--run-ignored",
            "all",
        ],
    )
    .discover()
    .unwrap();
    let selected = [
        test("second", "second::cases", "read"),
        test("first", "first::bin/first", "read"),
        test("first", "first::cases", "slow"),
        // The user's filter excludes this test, and the profile excludes the next one.
        test("first", "first::cases", "rename"),
        test("second", "second::perf", "read"),
        // Neither the renamed binary nor the deleted case exists.
        test("second", "second::old", "read"),
        test("second", "second::cases", "deleted"),
        // The package is part of the identity.
        test("first", "second::cases", "read"),
    ];

    let plan = suite.plan(&selected);
    assert_eq!(plan.tests(), &selected[..3].iter().cloned().collect());
    let run = planned(&dir, &plan);
    assert_eq!(executed(&dir, run), names(&selected[..3]));

    let empty = planned(&dir, &suite.plan(&selected[3..])).output().unwrap();
    assert_eq!(empty.status.code(), Some(4), "{}", stderr(&empty));
    assert!(stderr(&empty).contains("Starting 0 tests"));
}

// @mara verifies ADR-TWO-INVENTORIES
#[test]
fn losing_a_case_between_listings_invalidates_discovery() {
    let dir = workspace();
    let manifest = dir.path().join("first/Cargo.toml");
    let mut text = fs::read_to_string(&manifest).unwrap();
    text.push_str("[[test]]\nname = \"changing\"\nharness = false\n");
    fs::write(manifest, text).unwrap();
    fs::write(
        dir.path().join("first/tests/changing.rs"),
        r#"fn main() {
    let args: Vec<_> = std::env::args().collect();
    if args.iter().any(|a| a == "--list") && !args.iter().any(|a| a == "--ignored") {
        println!("stable: test");
        if std::fs::File::create_new("first-listing").is_ok() {
            println!("transient: test");
        }
    }
}
"#,
    )
    .unwrap();
    let result = nextest(&dir, &["--test", "changing"], &[]).discover();
    assert!(
        matches!(result, Err(DiscoveryError::Changed(id)) if id.nextest_id == "first::changing")
    );
}

// @mara verifies ADR-EXACT-EXECUTION
#[test]
fn each_plan_runs_under_its_own_profile() {
    let dir = workspace();
    let default = nextest(&dir, &[], &[]).discover().unwrap();
    let quick = nextest(&dir, &["-P", "quick"], &[]).discover().unwrap();
    let read = test("second", "second::cases", "read");
    let perf = test("second", "second::perf", "read");
    let all = default.plan([&read, &perf]);
    let limited = quick.plan(all.tests());
    assert_eq!(executed(&dir, planned(&dir, &limited)), names([&read]));
    assert_eq!(executed(&dir, planned(&dir, &all)), names([&read, &perf]));
}

// @mara verifies ADR-EXACT-EXECUTION
#[test]
fn planned_runs_preserve_nextests_capture_mode() {
    let dir = workspace();
    fs::write(
        dir.path().join("first/src/lib.rs"),
        "#[test] fn read() { println!(\"visible output\"); }",
    )
    .unwrap();
    for args in [
        &["--", "--nocapture"][..],
        &["--", "--no-capture", "read"],
        &["--", "--skip", "--nocapture"],
    ] {
        let request = nextest(&dir, &["-p", "first", "--lib"], args);
        let suite = request.discover().unwrap();
        let direct = direct(&request, "run", &[]).output().unwrap();
        let mut run = planned(&dir, &suite.plan(suite.eligible()));
        let planned = run.output().unwrap();
        assert!(direct.status.success(), "{}", stderr(&direct));
        assert!(planned.status.success(), "{}", stderr(&planned));
        let printed =
            |run: &Output| String::from_utf8_lossy(&run.stdout).contains("visible output");
        assert_eq!(printed(&planned), printed(&direct), "{args:?}");
    }
}

// @mara verifies REQ-TEST-SCOPE
#[test]
fn a_skipped_binary_stays_in_the_inventory_and_a_renamed_one_leaves_it() {
    let dir = workspace();
    let nextest = nextest(&dir, &["-P", "quick"], &["-E", "package(first)"]);
    let skipped = [
        test("second", "second::cases", "read"),
        test("second", "second::perf", "read"),
    ];

    // Nextest's filtered listing keeps the binaries and hides their cases.
    let filtered = direct(&nextest, "list", &["--message-format", "json"])
        .output()
        .unwrap();
    let filtered: serde_json::Value = serde_json::from_slice(&filtered.stdout).unwrap();
    for test in &skipped {
        let binary = &filtered["rust-suites"][&test.binary.nextest_id];
        assert_ne!(binary["status"], "listed");
        assert_eq!(binary["testcases"], serde_json::json!({}));
    }

    let before = nextest.discover().unwrap();
    for test in &skipped {
        assert_eq!(before.presence(test), Presence::Excluded, "{test:?}");
        let binary = &before.binaries()[&test.binary];
        assert!(binary.path.is_file());
        assert!(binary.cases.contains("read"));
    }
    let ignored = test("first", "first::cases", "slow");
    assert_eq!(before.presence(&ignored), Presence::Excluded);
    let old = test("first", "first::cases", "read");
    assert_eq!(before.presence(&old), Presence::Eligible);

    let tests = dir.path().join("first/tests");
    fs::rename(tests.join("cases.rs"), tests.join("renamed.rs")).unwrap();
    let after = nextest.discover().unwrap();
    let new = test("first", "first::renamed", "read");
    assert_eq!(before.presence(&new), Presence::Absent);
    assert_eq!(after.presence(&new), Presence::Eligible);
    assert_eq!(after.presence(&old), Presence::Absent);
    assert_eq!(after.presence(&skipped[0]), Presence::Excluded);

    // Nextest rejects the stale ID. The current plan omits it and keeps the live test.
    let stale = planned(&dir, &before.plan([&old])).output().unwrap();
    assert_eq!(stale.status.code(), Some(94));
    assert!(stderr(&stale).contains("didn't match any binary IDs"));
    let run = planned(&dir, &after.plan([&old, &new]));
    assert_eq!(executed(&dir, run), names([&new]));
}

// @mara verifies REQ-TEST-SCOPE
#[test]
fn a_successful_discovery_can_be_empty_but_a_failed_one_cannot() {
    let dir = workspace();
    // The deprecated platform option removes whole binaries from both inventories.
    let host = nextest(&dir, &["--platform-filter", "host"], &[])
        .discover()
        .unwrap();
    assert!(host.binaries().is_empty());
    assert!(host.eligible().is_empty());

    let empty = nextest(&dir, &[], &["-E", "test(=missing)"])
        .discover()
        .unwrap();
    assert!(empty.eligible().is_empty());
    assert_eq!(empty.binaries().len(), 6);

    for (common, filters) in [
        (&["-P", "missing"][..], &[][..]),
        (&[], &["-E", "binary_id(=second::old)"]),
        (&["-p", "missing"], &[]),
    ] {
        let error = nextest(&dir, common, filters).discover().unwrap_err();
        let DiscoveryError::Failed { stderr, .. } = &error else {
            panic!("{error}");
        };
        assert!(!stderr.is_empty());
        assert!(error.to_string().contains(stderr));
    }

    // Cargo's JSON messages share stdout with the inventory.
    let mixed = nextest(&dir, &["--cargo-message-format", "json"], &[]).discover();
    assert!(matches!(mixed, Err(DiscoveryError::Unreadable(_))));

    // The first filter skips whole binaries, and the second hides cases in a listed one.
    for filter in ["binary_id(=first::cases)", "test(=read)"] {
        let error = nextest(&dir, &["-E", filter], &[]).discover().unwrap_err();
        let DiscoveryError::Incomplete(binaries) = &error else {
            panic!("{error}");
        };
        assert!(binaries.contains(&test("second", "second", "read").binary));
        assert!(error.to_string().contains("second"));
    }

    let mut elsewhere = nextest(&dir, &[], &[]);
    elsewhere.working_directory = dir.path().join("missing");
    assert!(matches!(
        elsewhere.discover(),
        Err(DiscoveryError::Start(_))
    ));

    fs::write(dir.path().join("second/tests/perf.rs"), "broken").unwrap();
    let broken = nextest(&dir, &[], &["-E", "package(first)"]).discover();
    assert!(matches!(broken, Err(DiscoveryError::Failed { .. })));
}

// @mara verifies ADR-TWO-INVENTORIES
#[test]
fn a_plan_can_name_unusual_and_very_many_tests() {
    let dir = workspace();
    let manifest = dir.path().join("second/Cargo.toml");
    let mut text = fs::read_to_string(&manifest).unwrap();
    text.push_str("[[test]]\nname = \"custom\"\nharness = false\n");
    fs::write(manifest, text).unwrap();
    // The generated names alone exceed the 128 KiB limit for one Linux argument.
    fs::write(
        dir.path().join("second/tests/custom.rs"),
        r#"fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|arg| arg == "--list") && !args.iter().any(|arg| arg == "--ignored") {
        for name in ["a b", "p(q), r", "back\\slash", "é/x", " lead"] {
            println!("{name}: test");
        }
        for index in 0..2000 {
            println!("{}::{index}: test", "m".repeat(90));
        }
    }
}
"#,
    )
    .unwrap();
    let suite = nextest(&dir, &["--test", "custom"], &[])
        .discover()
        .unwrap();
    assert_eq!(suite.eligible().len(), 2005);

    let unusual = ["a b", "p(q), r", "back\\slash", "é/x", " lead"]
        .map(|name| test("second", "second::custom", name));
    let run = planned(&dir, &suite.plan(&unusual));
    assert_eq!(executed(&dir, run), names(&unusual));

    // Leave one test out so an unrestricted run would differ.
    let many: BTreeSet<_> = suite.eligible().iter().skip(1).cloned().collect();
    let run = planned(&dir, &suite.plan(&many));
    assert_eq!(executed(&dir, run), names(&many));
}
