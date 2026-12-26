use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use cargo_ripple::PackageName;
use cargo_ripple::baseline::{
    Baseline, BuildScripts, Context, Gap, Gaps, Hits, Identity, InputName, Link, Mismatch, Refresh,
    Revision, TestCoverage, TestEvidence, Value,
};
use cargo_ripple::build::ArtifactId;
use cargo_ripple::collection::{AttemptCoverage, Coverage};
use cargo_ripple::items::rust::RustSource;
use cargo_ripple::items::workspace::{Input, WorkspaceSnapshot};
use cargo_ripple::items::{ItemHash, ItemId, SourcePath};
use cargo_ripple::nextest::{TestBinaryId, TestId};

const SOURCE: &str = "pub fn read() -> u8 { 1 }\npub fn write() -> u8 { 2 }\n";

fn path(text: &str) -> SourcePath {
    SourcePath::new(text).unwrap()
}

fn item(name: &str) -> ItemId {
    ItemId {
        source: path("src/io.rs"),
        qualified_name: name.into(),
    }
}

fn snapshot(root: &str, source: &str) -> WorkspaceSnapshot {
    let rust = RustSource::parse(path("src/io.rs"), source.as_bytes());
    WorkspaceSnapshot {
        root: root.into(),
        workspace: PathBuf::new(),
        inputs: BTreeMap::from([(path("src/io.rs"), Input::Rust(rust))]),
        baseline_files: BTreeSet::new(),
    }
}

fn test_id(name: &str) -> TestId {
    TestId {
        binary: TestBinaryId {
            package: PackageName("io".into()),
            nextest_id: "io::it".into(),
        },
        name: name.into(),
    }
}

fn program() -> ArtifactId {
    ArtifactId::Executable {
        package: PackageName("io".into()),
        target: "io".into(),
    }
}

fn ran(items: &[&str]) -> Coverage {
    Coverage {
        items: items.iter().map(|name| item(name)).collect(),
        ..Coverage::default()
    }
}

fn revision(digit: char) -> Revision {
    Revision::new(&digit.to_string().repeat(40)).unwrap()
}

fn baseline(root: &str) -> Baseline {
    let snapshot = snapshot(root, SOURCE);
    let coverage = TestCoverage::of(&[AttemptCoverage::Recorded(ran(&["read"]))], &snapshot);
    let evidence = TestEvidence {
        coverage,
        origin: Some(revision('a')),
    };
    Baseline {
        path_base: snapshot.workspace,
        context: Context(BTreeMap::from([
            (InputName::Toolchain, Value::Text("rustc 1.90.0".into())),
            (InputName::Lockfile, Value::digest_of("lock")),
        ])),
        refresh: Refresh {
            at: 1_800_000_000,
            revision: Some(revision('a')),
        },
        inputs: snapshot.inputs,
        scripts: BuildScripts::default(),
        compiled: BTreeMap::new(),
        links: BTreeMap::new(),
        tests: BTreeMap::from([(test_id("reads"), evidence)]),
    }
}

fn hits(coverage: &TestCoverage) -> &Hits {
    match coverage {
        TestCoverage::Complete(hits) | TestCoverage::Incomplete { known: hits, .. } => hits,
        TestCoverage::Missing { .. } => panic!("no hits: {coverage:?}"),
    }
}

// @mara verifies ADR-EVIDENCE-IDENTITY
#[test]
fn the_identity_ignores_where_and_when_the_evidence_was_collected() {
    let first = baseline("/home/a/project");
    let mut copy = baseline("/srv/ci/project");
    copy.refresh.at += 3600;

    assert_eq!(first.identity(), copy.identity());
    assert_eq!(first.header().identity, first.identity());
    let text = first.identity().to_string();
    assert_eq!(text.len(), 64);
    assert_eq!(Identity::from_hex(&text), Some(first.identity()));
    assert_eq!(Identity::from_hex(&text.to_uppercase()), None);
    assert_eq!(Identity::from_hex(&text[1..]), None);
}

// @mara verifies ADR-EVIDENCE-IDENTITY
#[test]
fn each_kind_of_evidence_changes_the_identity() {
    let original = baseline("/project");
    let mut changed: Vec<(&str, Baseline)> = Vec::new();
    let mut change = |name, edit: &dyn Fn(&mut Baseline)| {
        let mut baseline = baseline("/project");
        edit(&mut baseline);
        changed.push((name, baseline));
    };
    let evidence = |baseline: &mut Baseline, edit: &dyn Fn(&mut Hits)| {
        let test = baseline.tests.get_mut(&test_id("reads")).unwrap();
        let TestCoverage::Complete(hits) = &mut test.coverage else {
            panic!("incomplete");
        };
        edit(hits);
    };

    change("path base", &|b| b.path_base = "crates/io".into());
    let compiled = |package: &str| BTreeMap::from([(path("src/io.in"), [package.into()].into())]);
    change("compiled file", &|b| b.compiled = compiled("one"));
    change("compiling package", &|b| b.compiled = compiled("two"));
    let links = |target: &str, leads_to_rust| {
        let target = target.into();
        let link = Link {
            target,
            leads_to_rust,
        };
        BTreeMap::from([(path("src/io.in"), link)])
    };
    change("link", &|b| b.links = links("one", false));
    change("target of a link", &|b| b.links = links("two", false));
    change("link to Rust", &|b| b.links = links("two", true));
    change("comparison revision", &|b| {
        b.refresh.revision = Some(revision('b'));
    });
    change("no comparison revision", &|b| b.refresh.revision = None);
    change("input content", &|b| {
        b.inputs = snapshot("/project", "pub fn read() -> u8 { 3 }\n").inputs;
    });
    change("script input", &|b| {
        let script = b.scripts.packages.entry("crates/io".into()).or_default();
        script.named.insert("schema".into());
    });
    change("unlisted content", &|b| {
        let content = ItemHash::new(*b"1").unwrap();
        b.scripts.unlisted.insert(path("local.key"), content);
    });
    change("context value", &|b| {
        let value = Value::Text("rustc 1.91.0".into());
        b.context.0.insert(InputName::Toolchain, value);
    });
    change("context input", &|b| {
        let name = InputName::Environment("TMPDIR".into());
        b.context.0.insert(name, Value::digest_of("/tmp"));
    });
    change("stored items", &|b| {
        // A damaged row keeps the digest of the file and changes what a comparison finds.
        let Some(Input::Rust(original)) = b.inputs.get(&path("src/io.rs")).cloned() else {
            panic!("no Rust input");
        };
        let mut other = RustSource::parse(path("src/io.rs"), b"pub fn read() -> u8 { 3 }\n");
        other.content = original.content;
        b.inputs.insert(path("src/io.rs"), Input::Rust(other));
    });
    change("stored item source", &|b| {
        let Some(Input::Rust(source)) = b.inputs.get_mut(&path("src/io.rs")) else {
            panic!("no Rust input");
        };
        let moved = RustSource::parse(path("src/other.rs"), SOURCE.as_bytes());
        source.items = moved.items;
    });
    change("unparsed input", &|b| {
        let Some(Input::Rust(source)) = b.inputs.get_mut(&path("src/io.rs")) else {
            panic!("no Rust input");
        };
        source.items = Err("unexpected token".into());
    });
    change("covered item", &|b| {
        evidence(b, &|hits| {
            hits.items.insert(item("write"), BTreeSet::new());
        });
    });
    change("observed program", &|b| {
        evidence(b, &|hits| {
            hits.programs.insert(program());
        });
    });
    change("file hit", &|b| {
        evidence(b, &|hits| {
            hits.files.insert(path("build.rs"));
        });
    });
    change("origin", &|b| {
        b.tests.get_mut(&test_id("reads")).unwrap().origin = Some(revision('b'));
    });
    change("gap", &|b| {
        b.tests.get_mut(&test_id("reads")).unwrap().coverage = TestCoverage::Missing {
            gaps: Gaps::new([Gap::NoProfile]).unwrap(),
        };
    });
    change("test", &|b| {
        let evidence = b.tests[&test_id("reads")].clone();
        b.tests.insert(test_id("writes"), evidence);
    });

    let mut seen = BTreeSet::from([original.identity()]);
    for (name, baseline) in &changed {
        assert!(seen.insert(baseline.identity()), "{name} left the identity");
    }
}

// @mara verifies ADR-CONTEXT-INPUTS
#[test]
fn a_comparison_names_each_input_that_differs() {
    let environment = InputName::Environment("TMPDIR".into());
    let baseline = Context(BTreeMap::from([
        (InputName::Toolchain, Value::Text("rustc 1.90.0".into())),
        (InputName::Nextest, Value::Text("0.9.100".into())),
        (InputName::Lockfile, Value::digest_of("lock")),
    ]));
    let mut current = baseline.clone();
    assert_eq!(baseline.differences(&current), []);

    let newer = Value::Text("rustc 1.91.0".into());
    current.0.insert(InputName::Toolchain, newer.clone());
    current.0.remove(&InputName::Lockfile);
    current
        .0
        .insert(environment.clone(), Value::digest_of("/tmp"));

    let differences = baseline.differences(&current);
    let expected = [
        Mismatch {
            input: InputName::Toolchain,
            baseline: Some(Value::Text("rustc 1.90.0".into())),
            current: Some(newer),
        },
        Mismatch {
            input: InputName::Lockfile,
            baseline: Some(Value::digest_of("lock")),
            current: None,
        },
        Mismatch {
            input: environment,
            baseline: None,
            current: Some(Value::digest_of("/tmp")),
        },
    ];
    assert_eq!(differences, expected);
    assert_ne!(Value::digest_of("/tmp"), Value::digest_of("/var/tmp"));
}

// @mara verifies ADR-CONTEXT-INPUTS
#[test]
fn every_input_name_survives_its_text_form() {
    let names = [
        (InputName::CollectorBuild, "collector-build"),
        (InputName::Instrumentation, "instrumentation"),
        (InputName::Toolchain, "toolchain"),
        (InputName::Nextest, "nextest"),
        (InputName::Target, "target"),
        (InputName::Manifests, "manifests"),
        (InputName::Lockfile, "lockfile"),
        (InputName::Packages, "packages"),
        (InputName::Features, "features"),
        (InputName::CompilerFlags, "compiler-flags"),
        (InputName::CargoProfile, "cargo-profile"),
        (InputName::NextestProfile, "nextest-profile"),
        (InputName::Options, "options"),
        (InputName::CargoConfiguration, "cargo-configuration"),
        (InputName::Environment("TMPDIR".into()), "env:TMPDIR"),
        (InputName::ScriptEnvironment("KEY".into()), "build-env:KEY"),
        (InputName::Runtime("souffle".into()), "runtime:souffle"),
        (InputName::Built("target/a.so".into()), "built:target/a.so"),
    ];
    for (name, text) in names {
        assert_eq!(name.to_string(), text);
        assert_eq!(text.parse(), Ok(name));
    }
    for unknown in [
        "",
        "env:",
        "build-env:",
        "runtime:",
        "built:",
        "test-threads",
        "Toolchain",
    ] {
        assert!(unknown.parse::<InputName>().is_err(), "{unknown}");
    }
}

// @mara verifies ADR-BASELINE-VALUE
#[test]
fn the_attempts_of_a_test_combine_into_one_outcome() {
    let snapshot = snapshot("/project", SOURCE);
    let read = AttemptCoverage::Recorded(ran(&["read"]));
    let write = AttemptCoverage::Recorded(ran(&["write"]));
    let partial = AttemptCoverage::Incomplete {
        known: ran(&["write"]),
        reason: "one profile is truncated".into(),
    };
    let unusable = AttemptCoverage::Unusable("malformed profile".into());
    let items =
        |coverage: &TestCoverage| -> Vec<_> { hits(coverage).items.keys().cloned().collect() };

    let both = TestCoverage::of(&[read.clone(), write], &snapshot);
    assert!(matches!(both, TestCoverage::Complete(_)));
    assert_eq!(items(&both), [item("read"), item("write")]);
    assert!(hits(&both).items.values().all(|hashes| hashes.len() == 1));

    let retried = TestCoverage::of(&[AttemptCoverage::Missing, read.clone()], &snapshot);
    assert_eq!(items(&retried), [item("read")]);
    let TestCoverage::Incomplete { gaps, .. } = retried else {
        panic!("a lost attempt cannot give complete coverage");
    };
    assert_eq!(gaps, Gaps::new([Gap::NoProfile]).unwrap());

    let recovered = TestCoverage::of(&[read, partial], &snapshot);
    assert_eq!(items(&recovered), [item("read"), item("write")]);
    let TestCoverage::Incomplete { gaps, .. } = recovered else {
        panic!("a truncated profile cannot give complete coverage");
    };
    assert_eq!(gaps, Gaps::new([Gap::LostHits]).unwrap());

    let lost = TestCoverage::of(&[AttemptCoverage::Missing, unusable], &snapshot);
    let gaps = Gaps::new([Gap::NoProfile, Gap::UnusableProfile]).unwrap();
    assert_eq!(lost, TestCoverage::Missing { gaps });
    // The diagnostic names a profile by process ID. It differs on each run.
    let again = AttemptCoverage::Unusable("12345-0.profraw: malformed".into());
    assert_eq!(
        lost,
        TestCoverage::of(&[AttemptCoverage::Missing, again], &snapshot)
    );
    let none = TestCoverage::of(&[], &snapshot);
    assert!(matches!(none, TestCoverage::Missing { .. }));
}

// @mara verifies ADR-BASELINE-VALUE
#[test]
fn stored_hits_name_no_local_directory() {
    let snapshot = snapshot("/home/a/project", SOURCE);
    let coverage = Coverage {
        items: [item("read"), item("removed")].into(),
        programs: [program()].into(),
        unmapped: [
            PathBuf::from("/home/a/project/build.rs"),
            PathBuf::from("/home/a/shared/lib.rs"),
        ]
        .into(),
        unresolved: BTreeSet::new(),
    };

    let stored = TestCoverage::of(&[AttemptCoverage::Recorded(coverage.clone())], &snapshot);
    let hits = hits(&stored);
    assert_eq!(hits.items.keys().collect::<Vec<_>>(), [&item("read")]);
    assert_eq!(hits.programs, [program()].into());
    // An item that the snapshot lacks falls back to its file.
    assert_eq!(hits.files, [path("build.rs"), path("src/io.rs")].into());
    // The hit outside the root has no portable name, so the coverage cannot be complete.
    let TestCoverage::Incomplete { gaps, .. } = &stored else {
        panic!("a hit outside the root was dropped: {stored:?}");
    };
    assert_eq!(*gaps, Gaps::new([Gap::OutsideRoot]).unwrap());

    let inside = Coverage {
        unmapped: [PathBuf::from("/home/a/project/build.rs")].into(),
        ..coverage
    };
    let stored = TestCoverage::of(&[AttemptCoverage::Recorded(inside.clone())], &snapshot);
    assert!(matches!(stored, TestCoverage::Complete(_)));

    // A remapped path can point into the root. It still names no file that the build compiled.
    let remapped = Coverage {
        unresolved: [PathBuf::from("/home/a/project/copy/io.rs")].into(),
        ..inside
    };
    let stored = TestCoverage::of(&[AttemptCoverage::Recorded(remapped)], &snapshot);
    let TestCoverage::Incomplete { known, gaps } = &stored else {
        panic!("an unresolved hit was taken for evidence: {stored:?}");
    };
    assert_eq!(*gaps, Gaps::new([Gap::UnresolvedSource]).unwrap());
    assert!(!known.files.contains(&path("copy/io.rs")));
}

// @mara verifies ADR-BASELINE-VALUE
#[test]
fn the_header_summarizes_what_status_reports() {
    let mut baseline = baseline("/project");
    baseline.refresh.revision = Some(revision('b'));
    let mut ran_program = ran(&["write"]);
    ran_program.programs.insert(program());
    let snapshot = snapshot("/project", SOURCE);
    let partial = TestEvidence {
        coverage: TestCoverage::of(
            &[
                AttemptCoverage::Recorded(ran_program),
                AttemptCoverage::Missing,
            ],
            &snapshot,
        ),
        origin: Some(revision('b')),
    };
    let missing = TestEvidence {
        coverage: TestCoverage::of(&[AttemptCoverage::Missing], &snapshot),
        origin: None,
    };
    baseline.tests.insert(test_id("writes"), partial);
    baseline.tests.insert(test_id("exits"), missing);

    let header = baseline.header();
    assert_eq!(header.identity, baseline.identity());
    assert_eq!(header.refresh.revision, Some(revision('b')));
    // The retained coverage of `reads` still names the collection at the older revision.
    assert_eq!(header.origins, [revision('a'), revision('b')].into());
    assert_eq!(header.programs, [program()].into());
    let gaps = BTreeMap::from([
        (test_id("exits"), Gaps::new([Gap::NoProfile]).unwrap()),
        (test_id("writes"), Gaps::new([Gap::NoProfile]).unwrap()),
    ]);
    assert_eq!(header.gaps, gaps);
}

#[test]
fn a_revision_is_a_full_object_id() {
    assert_eq!(revision('a').as_str(), "a".repeat(40));
    assert!(Revision::new(&"0".repeat(64)).is_some());
    for invalid in [
        "",
        "abc123",
        &"A".repeat(40),
        &"g".repeat(40),
        &"a".repeat(41),
    ] {
        assert!(Revision::new(invalid).is_none(), "{invalid}");
    }
}
