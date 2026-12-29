//! What a set of changes selects. All but the last tests use sources and evidence in memory.

use std::collections::{BTreeMap, BTreeSet};
use std::convert::Infallible;
use std::path::{Path, PathBuf};

use cargo_ripple::PackageName;
use cargo_ripple::baseline::{
    Baseline, BuildScripts, Context, CurrentInputs, Gap, Gaps, Hits, Refresh, ScriptInputs,
    TestCoverage, TestEvidence,
};
use cargo_ripple::build::ArtifactId;
use cargo_ripple::collection::{AttemptCoverage, Coverage};
use cargo_ripple::config::{LocalPackage, LocalPackages, RuleMatch, Workspace};
use cargo_ripple::items::rust::RustSource;
use cargo_ripple::items::workspace::{Input, InputChange, WorkspaceSnapshot};
use cargo_ripple::items::{ItemHash, ItemId, SourcePath};
use cargo_ripple::nextest::{Nextest, TestBinaryId, TestId};
use cargo_ripple::selection::{
    Answer, Cause, Comparison, Effect, Listing, Reason, Selection, select,
};

#[path = "common/project.rs"]
mod project;
use project::Project;

const LIB: &str = "crates/core/src/lib.rs";
const SOURCE: &str = "pub fn read() -> u8 { 1 }\npub fn write() -> u8 { 2 }\n";

fn path(text: &str) -> SourcePath {
    SourcePath::new(text).unwrap()
}

fn paths(texts: &[&str]) -> BTreeSet<SourcePath> {
    texts.iter().map(|text| path(text)).collect()
}

/// One rule with the filterset `none()` matches each of these paths.
fn silencing(texts: &[&str]) -> BTreeMap<SourcePath, Vec<String>> {
    let rules = || vec!["rule[0]".to_owned()];
    texts.iter().map(|text| (path(text), rules())).collect()
}

fn item(name: &str) -> ItemId {
    ItemId {
        source: path(LIB),
        qualified_name: name.into(),
    }
}

/// `core reads` is the test `reads` of the package `core`.
fn test_id(text: &str) -> TestId {
    let (package, name) = text.split_once(' ').unwrap();
    TestId {
        binary: TestBinaryId {
            package: PackageName(package.into()),
            nextest_id: package.into(),
        },
        name: name.into(),
    }
}

fn snapshot(files: &BTreeMap<&str, &str>) -> WorkspaceSnapshot {
    let input = |(name, text): (&&str, &&str)| {
        let input = match name.ends_with(".rs") {
            true => Input::Rust(RustSource::parse(path(name), text.as_bytes())),
            false => Input::Other(ItemHash::new(text.as_bytes()).unwrap()),
        };
        (path(name), input)
    };
    WorkspaceSnapshot {
        root: "/project".into(),
        workspace: PathBuf::new(),
        inputs: files.iter().map(input).collect(),
        baseline_files: BTreeSet::new(),
    }
}

/// `app` depends on `core`. `tool` depends on neither, but one of its tests starts a program that
/// runs `core::write`.
struct World {
    baseline: Baseline,
    after: WorkspaceSnapshot,
    changes: BTreeMap<SourcePath, InputChange>,
    context_files: BTreeSet<SourcePath>,
    explained: BTreeSet<SourcePath>,
    silencing: BTreeMap<SourcePath, Vec<String>>,
    relinked: BTreeSet<SourcePath>,
    packages: LocalPackages,
    eligible: BTreeSet<TestId>,
    rules: Vec<RuleMatch>,
}

impl World {
    /// Start with `source` as the library of `core`. An edit without text removes the file.
    fn new(source: &str, edits: &[(&str, Option<&str>)]) -> Self {
        let mut files = BTreeMap::from([
            (LIB, source),
            ("crates/app/src/lib.rs", "pub fn main() {}\n"),
            ("crates/core/table.txt", "1"),
            ("crates/core/template.inc", "1"),
            ("notes.txt", "1"),
            ("Cargo.toml", "1"),
        ]);
        let before = snapshot(&files);
        for (name, text) in edits {
            match text {
                Some(text) => drop(files.insert(name, text)),
                None => drop(files.remove(name)),
            }
        }
        let after = snapshot(&files);
        let changes = before.changes_to(&after).unwrap();

        let ran = |items: &[&str], unmapped: &[&str]| Coverage {
            items: items.iter().map(|name| item(name)).collect(),
            unmapped: unmapped.iter().map(|name| before.root.join(name)).collect(),
            programs: [program()].into(),
            ..Coverage::default()
        };
        let tests = [
            ("core reads", ran(&["read"], &[])),
            ("core writes", ran(&["write"], &[])),
            ("core includes", ran(&[], &["crates/core/template.inc"])),
            ("app idles", ran(&[], &[])),
            ("tool idles", ran(&[], &[])),
            ("tool starts", ran(&["write"], &[])),
        ];
        let tests: BTreeMap<_, _> = tests
            .into_iter()
            .map(|(name, coverage)| {
                let coverage = TestCoverage::of(&[AttemptCoverage::Recorded(coverage)], &before);
                assert!(matches!(coverage, TestCoverage::Complete(_)));
                let origin = None;
                (test_id(name), TestEvidence { coverage, origin })
            })
            .collect();

        let package = |name: &str, dependencies: &[&str]| {
            let package = LocalPackage {
                name: PackageName(name.into()),
                dependencies: dependencies.iter().map(Into::into).collect(),
                normal: dependencies.iter().map(Into::into).collect(),
                build: BTreeSet::new(),
                replaces: false,
                proc_macro: false,
                compile_time: BTreeSet::new(),
            };
            (PathBuf::from("crates").join(name), package)
        };
        Self {
            eligible: tests.keys().cloned().collect(),
            baseline: Baseline {
                path_base: PathBuf::new(),
                context: Context::default(),
                refresh: Refresh {
                    at: 0,
                    revision: None,
                },
                inputs: before.inputs,
                scripts: BuildScripts::default(),
                compiled: BTreeMap::new(),
                links: BTreeMap::new(),
                tests,
            },
            after,
            changes,
            context_files: BTreeSet::new(),
            explained: BTreeSet::new(),
            silencing: BTreeMap::new(),
            relinked: BTreeSet::new(),
            packages: LocalPackages(BTreeMap::from([
                package("core", &[]),
                package("app", &["crates/core"]),
                package("tool", &[]),
            ])),
            rules: vec![],
        }
    }

    fn edit(source: &str, edited: &str) -> Self {
        Self::new(source, &[(LIB, Some(edited))])
    }

    fn comparison(&self) -> Comparison<'_> {
        Comparison {
            baseline: &self.baseline,
            current: &self.after.inputs,
            changes: &self.changes,
            context_files: &self.context_files,
            explained: &self.explained,
            silencing: &self.silencing,
            relinked: &self.relinked,
            packages: &self.packages,
        }
    }

    fn select(&self) -> Selection<'_> {
        let listing = Listing {
            eligible: self.eligible.clone(),
            rules: self.rules.clone(),
        };
        let selection = select(self.comparison(), || Ok::<_, Infallible>(listing)).unwrap();
        assert!(selection.changes.keys().copied().eq(self.changes.keys()));
        selection
    }
}

fn program() -> ArtifactId {
    ArtifactId::Executable {
        package: PackageName("core".into()),
        target: "server".into(),
    }
}

/// The effect of one path, such as `packages app core: Unparsed`.
fn effect(selection: &Selection<'_>, name: &str) -> String {
    let causes = |causes: &BTreeSet<Cause>| {
        assert!(!causes.is_empty());
        let causes: Vec<_> = causes.iter().map(|cause| format!("{cause:?}")).collect();
        causes.join(" ")
    };
    match &selection.changes[&path(name)].effect {
        Effect::Harmless => "harmless".into(),
        Effect::Tests => "tests".into(),
        Effect::Packages {
            causes: why,
            packages,
        } => {
            let names: Vec<_> = packages.iter().map(|name| name.0.as_str()).collect();
            format!("packages {}: {}", names.join(" "), causes(why))
        }
        Effect::Unbounded { causes: why } => format!("unbounded: {}", causes(why)),
    }
}

/// One line for each selected test with all its reasons.
fn selected(selection: &Selection<'_>) -> Vec<String> {
    let Answer::Tests { tests, rules } = &selection.answer else {
        panic!("{selection:?}")
    };
    let line = |reason: &Reason| match reason {
        Reason::ChangedItem { path, items } => {
            assert!(items.iter().all(|item| item.source == **path));
            let names: Vec<_> = items.iter().map(|id| id.qualified_name.as_str()).collect();
            format!("item {}", names.join(" "))
        }
        Reason::ChangedFile { path } => format!("file {}", path.as_path().display()),
        Reason::UncertainChange { cause, .. } => format!("{cause:?}"),
        Reason::PathRule { matched } => format!("rule {}", rules[*matched].rule),
        Reason::NewTest => "new".into(),
        Reason::CoverageGap { gaps } => format!("gap {:?}", gaps.as_set()),
    };
    let tests = tests.iter().map(|(test, reasons)| {
        let reasons: Vec<_> = reasons.as_slice().iter().map(line).collect();
        assert!(!reasons.is_empty());
        format!("{test}: {}", reasons.join(", "))
    });
    tests.collect()
}

// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies REQ-ITEM-CHANGES
#[test]
fn comments_and_formatting_select_nothing() {
    let edited = "// Why.\npub fn read() -> u8 {\n    1\n}\n\npub fn write() -> u8 { 2 }\n";
    let world = World::edit(SOURCE, edited);
    let selection = world.select();
    assert_eq!(effect(&selection, LIB), "harmless");
    assert_eq!(selected(&selection), [""; 0]);
    // The report still tells who ran the file.
    let change = &selection.changes[&path(LIB)];
    let covering = ["core reads", "core writes", "tool starts"].map(test_id);
    assert!(change.covering.iter().copied().eq(&covering));
    assert!(change.programs.iter().copied().eq(&[program()]));
}

// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies REQ-ITEM-CHANGES
#[test]
fn a_changed_function_selects_exactly_the_tests_that_recorded_it() {
    let removed = "pub fn write() -> u8 { 2 }\n";
    let cases = [
        // The body, a signature, an attribute, and a removal.
        (SOURCE.replace("{ 1 }", "{ 3 }"), "tests"),
        (SOURCE.replace("read() -> u8", "read() -> i8"), "tests"),
        (
            SOURCE.replace("pub fn read", "#[inline] pub fn read"),
            "tests",
        ),
        (removed.into(), "tests"),
    ];
    for (edited, expected) in cases {
        let world = World::edit(SOURCE, &edited);
        let selection = world.select();
        assert_eq!(effect(&selection, LIB), expected, "{edited}");
        assert_eq!(selected(&selection), ["core reads: item read"], "{edited}");
    }
}

// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies REQ-UNCERTAIN-CHANGES
#[test]
fn an_ambiguous_function_selects_the_tests_of_every_candidate() {
    let source = "#[cfg(unix)] pub fn read() -> u8 { 1 }\n\
                  #[cfg(windows)] pub fn read() -> u8 { 3 }\n\
                  pub fn write() -> u8 { 2 }\n";
    let world = World::edit(source, &source.replace("{ 3 }", "{ 4 }"));
    let selection = world.select();
    assert_eq!(effect(&selection, LIB), "tests");
    assert_eq!(selected(&selection), ["core reads: item read"]);

    // Two bodies trade places, so the set of hashes stays the same.
    let source = |unix, windows| {
        format!(
            "struct S;\n#[cfg(unix)] impl S {{ fn read() -> u8 {{ {unix} }} }}\n\
             #[cfg(windows)] impl S {{ fn read() -> u8 {{ {windows} }} }}\n\
             pub fn write() -> u8 {{ 2 }}\n"
        )
    };
    let mut world = World::edit(&source(1, 3), &source(3, 1));
    let before = WorkspaceSnapshot {
        inputs: world.baseline.inputs.clone(),
        ..world.after.clone()
    };
    let coverage = Coverage {
        items: [item("<S>::read")].into(),
        ..Coverage::default()
    };
    let evidence = world.baseline.tests.get_mut(&test_id("core reads"));
    evidence.unwrap().coverage = TestCoverage::of(&[AttemptCoverage::Recorded(coverage)], &before);
    let selection = world.select();
    assert_eq!(effect(&selection, LIB), "tests");
    assert_eq!(selected(&selection), ["core reads: item <S>::read"]);
}

// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies REQ-UNCERTAIN-CHANGES
#[test]
fn unchanged_code_that_observes_its_position_selects_the_tests_that_recorded_it() {
    let cases = [
        "pub fn read() -> u32 { line!() }\npub fn write() -> u8 { 2 }\n",
        "pub fn read() -> u32 { unknown!() }\npub fn write() -> u8 { 2 }\n",
    ];
    for source in cases {
        let world = World::edit(source, &format!("\n{source}"));
        let selection = world.select();
        assert_eq!(effect(&selection, LIB), "tests", "{source}");
        assert_eq!(selected(&selection), ["core reads: item read"], "{source}");
    }

    // Moving a function past a macro definition can change what its macros mean.
    let read = "pub fn read() { println!() }\n";
    let write = "pub fn write() -> u8 { 2 }\n";
    let rules = "macro_rules! println { () => {} }\n";
    let world = World::edit(
        &[read, rules, write].concat(),
        &[rules, read, write].concat(),
    );
    let selection = world.select();
    assert_eq!(effect(&selection, LIB), "tests");
    assert_eq!(selected(&selection), ["core reads: item read"]);
}

// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies REQ-UNCERTAIN-CHANGES
#[test]
fn a_change_that_no_hit_can_bound_selects_the_package_and_its_dependents() {
    let constant = format!("const LINE: u32 = line!();\n{SOURCE}");
    let cases = [
        (
            SOURCE,
            format!("{SOURCE}pub fn more() {{}}\n"),
            "AddedFunction",
        ),
        (SOURCE, format!("mod more;\n{SOURCE}"), "OutsideFunctions"),
        (SOURCE, format!("{SOURCE}}}"), "Unparsed"),
        (&constant, format!("\n{constant}"), "Position"),
    ];
    for (source, edited, cause) in cases {
        let world = World::edit(source, &edited);
        let selection = world.select();
        let expected = format!("packages app core: {cause}");
        assert_eq!(effect(&selection, LIB), expected);
        let selected = selected(&selection);
        // `app` inlines code of `core`. The program that `tool starts` ran holds some too.
        let tests: Vec<_> = selected
            .iter()
            .map(|line| line.split_once(':').unwrap().0)
            .collect();
        let expected = [
            "app idles",
            "core includes",
            "core reads",
            "core writes",
            "tool starts",
        ];
        assert_eq!(tests, expected, "{edited}");
        assert!(selected.iter().all(|line| line.ends_with(cause)));
    }

    // A function that differs can also reach further than its own tests.
    let cases = [
        ("pub const fn read() -> u8 { 1 }", "CompileTime"),
        (
            "#[other::rewrite] pub fn read() -> u8 { 1 }",
            "AttributeMacro",
        ),
        (
            "pub fn read() -> u8 { struct S; impl Drop for S { fn drop(&mut self) {} } 1 }",
            "LocalDeclaration",
        ),
        ("pub fn read() -> u8 { 1 }", "Resolution"),
    ];
    for (source, cause) in cases {
        let edited = match cause {
            "Resolution" => source.replace("pub ", ""),
            _ => source.replace(" 1 }", " 9 }"),
        };
        assert_ne!(edited, source);
        let write = "\npub fn write() -> u8 { 2 }\n";
        let world = World::edit(&(source.to_owned() + write), &(edited + write));
        let selection = world.select();
        let expected = format!("packages app core: {cause}");
        assert_eq!(effect(&selection, LIB), expected);
        let expected = [
            format!("app idles: {cause}"),
            format!("core includes: {cause}"),
            format!("core reads: item read, {cause}"),
            format!("core writes: {cause}"),
            format!("tool starts: {cause}"),
        ];
        assert_eq!(selected(&selection), expected);
    }
}

// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies REQ-UNCERTAIN-CHANGES
#[test]
fn unchanged_code_that_observes_its_position_and_can_reach_further_selects_the_package() {
    let write = "pub fn write() -> u8 { 2 }\n";
    let rules = "macro_rules! println { () => {} }\n";
    let line = "pub const fn read() -> u32 { line!() }\n";
    let print = "pub const fn read() { println!() }\n";
    let rewritten = "#[other::rewrite] pub fn read() -> u32 { 1 }\n";
    let cases = [
        ([line, write, ""], ["\n", line, write], "CompileTime"),
        ([print, rules, write], [rules, print, write], "CompileTime"),
    ];
    // An attribute macro alone keeps a moved function with the tests that recorded it.
    let moved = ["\n", rewritten, write].concat();
    let world = World::edit(&[rewritten, write].concat(), &moved);
    assert!(effect(&world.select(), LIB).starts_with("tests"));
    for (source, edited, cause) in cases {
        let world = World::edit(&source.concat(), &edited.concat());
        let selection = world.select();
        let expected = format!("packages app core: {cause}");
        assert_eq!(effect(&selection, LIB), expected);
        let expected = [
            format!("app idles: {cause}"),
            format!("core includes: {cause}"),
            format!("core reads: item read, {cause}"),
            format!("core writes: {cause}"),
            format!("tool starts: {cause}"),
        ];
        assert_eq!(selected(&selection), expected);
    }
}

// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies REQ-UNCERTAIN-CHANGES
#[test]
fn an_edit_to_code_that_runs_at_compile_time_selects_the_package() {
    let edited = SOURCE.replace("{ 1 }", "{ 3 }");
    let mut world = World::edit(SOURCE, &edited);
    let core = PathBuf::from("crates/core");
    let every = [
        "app idles: CompileTime",
        "core includes: CompileTime",
        "core reads: item read, CompileTime",
        "core writes: CompileTime",
        "tool starts: CompileTime",
    ];
    // Any file of a package with a procedural macro.
    world.packages.0.get_mut(&core).unwrap().proc_macro = true;
    let selection = world.select();
    assert_eq!(effect(&selection, LIB), "packages app core: CompileTime");
    assert_eq!(selected(&selection), every);

    // The source of a build script.
    let package = world.packages.0.get_mut(&core).unwrap();
    package.proc_macro = false;
    package.compile_time.insert(LIB.into());
    let selection = world.select();
    assert_eq!(effect(&selection, LIB), "packages app core: CompileTime");
    assert_eq!(selected(&selection), every);

    // The build script of another package.
    let package = world.packages.0.get_mut(&core).unwrap();
    package.compile_time.clear();
    let tool = world.packages.0.get_mut(&PathBuf::from("crates/tool"));
    tool.unwrap().compile_time.insert(LIB.into());
    let expected = "packages app core tool: CompileTime";
    assert_eq!(effect(&world.select(), LIB), expected);

    // A build script need not be a Rust file, and a rule does not bound it.
    let script = "crates/core/generate";
    let mut other = World::new(SOURCE, &[(script, Some("2"))]);
    other.explained = paths(&[script]);
    let tool = other.packages.0.get_mut(&PathBuf::from("crates/tool"));
    tool.unwrap().compile_time.insert(script.into());
    let expected = "packages app core tool: CompileTime Unexplained";
    assert_eq!(effect(&other.select(), script), expected);
    other.silencing = silencing(&[script]);
    let selection = other.select();
    assert_eq!(effect(&selection, script), expected);
    assert!(selection.changes[&path(script)].silenced_by.is_empty());

    // Outside every local package.
    world.packages.0.remove(&core);
    let selection = world.select();
    assert_eq!(effect(&selection, LIB), "unbounded: CompileTime");
    assert!(matches!(selection.answer, Answer::FullSuite));

    // A comment is still harmless.
    let mut world = World::edit(SOURCE, &format!("// Why.\n{SOURCE}"));
    let package = world.packages.0.get_mut(&core).unwrap();
    package.proc_macro = true;
    package.compile_time.insert(LIB.into());
    assert_eq!(effect(&world.select(), LIB), "harmless");
}

// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies REQ-UNCERTAIN-CHANGES
#[test]
fn an_edit_to_a_library_that_runs_at_compile_time_selects_the_packages_that_call_it() {
    let edited = SOURCE.replace("{ 1 }", "{ 3 }");
    let core = PathBuf::from("crates/core");
    let tool = PathBuf::from("crates/tool");
    let calling = |source: &str, edited: &str, proc_macro: bool| {
        let mut world = World::edit(source, edited);
        let package = world.packages.0.get_mut(&tool).unwrap();
        package.dependencies.insert(core.clone());
        package.proc_macro = proc_macro;
        let kind = match proc_macro {
            true => &mut package.normal,
            false => &mut package.build,
        };
        kind.insert(core.clone());
        world
    };
    for proc_macro in [false, true] {
        // `core` and `app` keep the tests that recorded the function.
        let mut world = calling(SOURCE, &edited, proc_macro);
        let expected = [
            "core reads: item read",
            "tool idles: CompileTime",
            "tool starts: CompileTime",
        ];
        assert_eq!(selected(&world.select()), expected);

        // No rule silences code.
        world.explained = paths(&[LIB]);
        world.silencing = silencing(&[LIB]);
        let selection = world.select();
        assert_eq!(effect(&selection, LIB), "packages tool: CompileTime");
        assert_eq!(selected(&selection), expected);
        assert!(selection.changes[&path(LIB)].silenced_by.is_empty());

        let world = calling(SOURCE, &format!("// Why.\n{SOURCE}"), proc_macro);
        assert_eq!(effect(&world.select(), LIB), "harmless");
    }

    // Tests that use the library do not run during compilation.
    let mut world = World::edit(SOURCE, &edited);
    let package = world.packages.0.get_mut(&tool).unwrap();
    package.dependencies.insert(core);
    package.proc_macro = true;
    let selection = world.select();
    assert_eq!(effect(&selection, LIB), "tests");
    assert_eq!(selected(&selection), ["core reads: item read"]);
}

// @mara verifies ADR-CHANGE-EFFECTS
#[test]
fn a_file_that_a_build_script_reads_selects_the_package_of_the_script() {
    let named = |package: &str, path: &str| {
        let script = ScriptInputs {
            named: [path.into()].into(),
            ..ScriptInputs::default()
        };
        (PathBuf::from(package), script)
    };
    // Tests with hits in the file keep their own reasons.
    let mut world = World::edit(SOURCE, &SOURCE.replace("{ 1 }", "{ 3 }"));
    world.baseline.scripts.packages = [named("crates/tool", "crates/core/src")].into();
    let selection = world.select();
    assert_eq!(effect(&selection, LIB), "packages tool: CompileTime");
    let expected = [
        "core reads: item read",
        "tool idles: CompileTime",
        "tool starts: CompileTime",
    ];
    assert_eq!(selected(&selection), expected);

    // Only `none()` silences data, whether the script names it, includes it, or names nothing.
    let table = "crates/core/table.txt";
    let mut world = World::new(SOURCE, &[(table, Some("2"))]);
    let compiling = |path: &str| {
        let script = ScriptInputs {
            modules: [path.into()].into(),
            ..ScriptInputs::default()
        };
        (PathBuf::from("crates/tool"), script)
    };
    let names_nothing = ScriptInputs {
        names_nothing: true,
        ..ScriptInputs::default()
    };
    let of_tool = "packages app core tool: CompileTime Unexplained";
    for (script, expected) in [
        (named("crates/tool", table), of_tool),
        (compiling(table), of_tool),
        (
            ("crates/core".into(), names_nothing),
            "packages app core: CompileTime Unexplained",
        ),
    ] {
        world.baseline.scripts.packages = [script].into();
        world.explained.clear();
        world.silencing.clear();
        assert_eq!(effect(&world.select(), table), expected);
        world.explained = paths(&[table]);
        assert_eq!(effect(&world.select(), table), expected);
        world.silencing = silencing(&[table]);
        let selection = world.select();
        assert_eq!(effect(&selection, table), "tests");
        assert!(!selection.changes[&path(table)].silenced_by.is_empty());
    }
    world.silencing.clear();

    // Not even `none()` silences code that the script compiles. The script can also read a comment
    // as text, and that is data.
    let commented = format!("// Why.\n{SOURCE}");
    let of_script = "packages tool: CompileTime";
    for (after, script, expected, silenced) in [
        (
            &SOURCE.replace("{ 1 }", "{ 3 }"),
            compiling(LIB),
            of_script,
            false,
        ),
        (&commented, compiling(LIB), "harmless", true),
        (
            &SOURCE.replace("{ 1 }", "{ 3 }"),
            named("crates/tool", LIB),
            "tests",
            true,
        ),
    ] {
        let mut edited = World::edit(SOURCE, after);
        edited.baseline.scripts.packages = [script].into();
        edited.explained = paths(&[LIB]);
        assert_eq!(effect(&edited.select(), LIB), of_script);
        edited.silencing = silencing(&[LIB]);
        let selection = edited.select();
        assert_eq!(effect(&selection, LIB), expected);
        let rules = selection.changes[&path(LIB)].silenced_by;
        assert_eq!(!rules.is_empty(), silenced);
    }

    // Nothing is known about the dependents of this package.
    world.baseline.scripts.packages = [named("vendor/other", table)].into();
    let expected = "unbounded: CompileTime Unexplained";
    assert_eq!(effect(&world.select(), table), expected);
}

// @mara verifies ADR-CHANGE-EFFECTS
#[test]
fn a_file_with_hits_outside_every_function_selects_the_tests_that_have_them() {
    let name = "crates/core/template.inc";
    let world = World::new(SOURCE, &[(name, Some("2"))]);
    let selection = world.select();
    assert_eq!(effect(&selection, name), "tests");
    let expected = [format!("core includes: file {name}")];
    assert_eq!(selected(&selection), expected);

    // The compiled code is the same after an edit to a comment, so such a hit does not count.
    let mut world = World::edit(SOURCE, &format!("// Why.\n{SOURCE}"));
    let includes = world.baseline.tests.get_mut(&test_id("core includes"));
    let mut hits = Hits::default();
    hits.files.insert(path(LIB));
    includes.unwrap().coverage = TestCoverage::Complete(hits);
    let selection = world.select();
    assert_eq!(effect(&selection, LIB), "harmless");
    assert_eq!(selected(&selection), [""; 0]);

    // Any other edit does.
    let mut other = World::edit(SOURCE, &SOURCE.replace("{ 1 }", "{ 3 }"));
    other.baseline.tests = world.baseline.tests.clone();
    let selection = other.select();
    let expected = [
        format!("core includes: file {LIB}"),
        "core reads: item read".into(),
    ];
    assert_eq!(selected(&selection), expected);
}

// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies REQ-UNCERTAIN-CHANGES
#[test]
fn an_unexplained_path_selects_its_package_or_the_whole_suite() {
    let name = "crates/core/table.txt";
    let world = World::new(SOURCE, &[(name, Some("2"))]);
    let selection = world.select();
    assert_eq!(effect(&selection, name), "packages app core: Unexplained");
    assert_eq!(
        selected(&selection),
        [
            "app idles: Unexplained",
            "core includes: Unexplained",
            "core reads: Unexplained",
            "core writes: Unexplained",
        ]
    );

    // An unbounded change needs no list of tests, so nothing is built.
    for (name, text, cause) in [
        ("notes.txt", "2", "Unexplained"),
        (
            "build/gen.rs",
            "fn main() {}",
            "AddedFunction OutsideFunctions",
        ),
    ] {
        let mut world = World::new(SOURCE, &[(name, Some(text)), (LIB, None)]);
        let found = {
            let refuse = || -> Result<Listing, Infallible> { panic!("built the tests") };
            let selection = select(world.comparison(), refuse).unwrap();
            assert!(matches!(selection.answer, Answer::FullSuite));
            // Every other path still has its effect.
            assert!(effect(&selection, LIB).starts_with("packages app core"));
            effect(&selection, name)
        };
        let causes: BTreeSet<_> = cause.split(' ').collect();
        let found = found.strip_prefix("unbounded: ").unwrap();
        assert_eq!(found.split(' ').collect::<BTreeSet<_>>(), causes);
        // With a package at the root, the same path has one.
        let root = LocalPackage {
            name: PackageName("root".into()),
            dependencies: BTreeSet::new(),
            normal: BTreeSet::new(),
            build: BTreeSet::new(),
            replaces: false,
            proc_macro: false,
            compile_time: BTreeSet::new(),
        };
        world.packages.0.insert(PathBuf::new(), root);
        assert!(effect(&world.select(), name).starts_with("packages root:"));
    }
}

// @mara verifies ADR-CHANGE-EFFECTS
#[test]
fn a_file_that_the_equal_context_read_is_harmless() {
    let mut world = World::new(SOURCE, &[("Cargo.toml", Some("2"))]);
    assert!(matches!(world.select().answer, Answer::FullSuite));
    world.context_files = paths(&["Cargo.toml"]);
    let selection = world.select();
    assert_eq!(effect(&selection, "Cargo.toml"), "harmless");
    assert_eq!(selected(&selection), [""; 0]);
}

// @mara verifies ADR-CHANGE-EFFECTS
#[test]
fn a_rule_explains_its_paths_and_adds_its_tests() {
    let mut world = World::new(SOURCE, &[("notes.txt", Some("2"))]);
    world.explained = paths(&["notes.txt"]);
    let rule = |tests: &[&str]| RuleMatch {
        rule: 7,
        paths: paths(&["notes.txt"]),
        tests: tests.iter().map(|test| test_id(test)).collect(),
    };
    world.rules = vec![rule(&["app idles"])];
    let selection = world.select();
    assert_eq!(effect(&selection, "notes.txt"), "tests");
    assert_eq!(selected(&selection), ["app idles: rule 7"]);

    // `none()` declares that the path affects no test.
    world.rules = vec![rule(&[])];
    let selection = world.select();
    assert_eq!(effect(&selection, "notes.txt"), "tests");
    assert_eq!(selected(&selection), [""; 0]);

    // A rule adds tests. It does not narrow what a change to Rust code can reach.
    let mut world = World::edit(SOURCE, &format!("mod more;\n{SOURCE}"));
    world.explained = paths(&[LIB]);
    let expected = "packages app core: OutsideFunctions";
    assert_eq!(effect(&world.select(), LIB), expected);
}

// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies REQ-UNCERTAIN-CHANGES
#[test]
fn both_paths_of_a_rename_count() {
    let moved = "crates/tool/src/moved.rs";
    let world = World::new(SOURCE, &[(LIB, None), (moved, Some(SOURCE))]);
    let selection = world.select();
    assert_eq!(
        effect(&selection, LIB),
        "packages app core: OutsideFunctions"
    );
    assert_eq!(
        effect(&selection, moved),
        "packages tool: OutsideFunctions AddedFunction"
    );
    assert_eq!(
        selected(&selection),
        [
            "app idles: OutsideFunctions",
            "core includes: OutsideFunctions",
            "core reads: item read, OutsideFunctions",
            "core writes: item write, OutsideFunctions",
            "tool idles: OutsideFunctions, AddedFunction",
            "tool starts: item write, OutsideFunctions, OutsideFunctions, AddedFunction",
        ]
    );
}

// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies REQ-TEST-SCOPE
#[test]
fn new_tests_and_gaps_are_selected_without_any_change() {
    let mut world = World::new(SOURCE, &[]);
    world.eligible.insert(test_id("app fresh"));
    let gaps = |gap| Gaps::new([gap]).unwrap();
    let reads = world.baseline.tests.get_mut(&test_id("core reads"));
    let reads = reads.unwrap();
    reads.coverage = TestCoverage::Incomplete {
        known: reads.coverage.known().unwrap().clone(),
        gaps: gaps(Gap::LostHits),
    };
    let writes = world.baseline.tests.get_mut(&test_id("core writes"));
    writes.unwrap().coverage = TestCoverage::Missing {
        gaps: gaps(Gap::NoProfile),
    };
    assert_eq!(
        selected(&world.select()),
        [
            "app fresh: new",
            "core reads: gap {LostHits}",
            "core writes: gap {NoProfile}",
        ]
    );
}

// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies REQ-TEST-SCOPE
#[test]
fn a_test_that_is_absent_or_excluded_gets_no_verdict() {
    let mut world = World::edit(SOURCE, &SOURCE.replace("{ 2 }", "{ 3 }"));
    let expected = ["core writes: item write", "tool starts: item write"];
    assert_eq!(selected(&world.select()), expected);
    world.eligible.remove(&test_id("core writes"));
    let selection = world.select();
    assert_eq!(selected(&selection), expected[1..]);
    // It stays in the evidence of the path.
    let covering = &selection.changes[&path(LIB)].covering;
    assert!(covering.contains(&test_id("core writes")));
}

// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies REQ-ITEM-CHANGES
#[test]
fn each_test_is_compared_with_the_version_that_it_ran() {
    // A refresh kept the evidence of an excluded test. Its file has not changed since.
    let edited = SOURCE.replace("{ 1 }", "{ 3 }");
    let mut world = World::edit(SOURCE, &edited);
    world.baseline.inputs = world.after.inputs.clone();
    world.changes.clear();
    let selection = world.select();
    assert_eq!(selected(&selection), ["core reads: item read"]);

    // An edit back to the version that the tests ran leaves nothing to run again.
    let mut world = World::edit(SOURCE, SOURCE);
    world.baseline.inputs = snapshot(&BTreeMap::from([(LIB, &*edited)])).inputs;
    let before = WorkspaceSnapshot {
        inputs: world.baseline.inputs.clone(),
        ..world.after.clone()
    };
    world.after.inputs.retain(|name, _| *name == path(LIB));
    world.changes = before.changes_to(&world.after).unwrap();
    let selection = world.select();
    assert_eq!(effect(&selection, LIB), "tests");
    assert_eq!(selected(&selection), [""; 0]);
}

/// The request that the real Cargo and nextest answer in the workspace `ws`.
fn request(project: &Project) -> Nextest {
    let removed = std::env::vars_os().map(|(name, _)| (name, None));
    let mut environment: BTreeMap<_, _> = removed.collect();
    let given = project.environment.iter();
    environment.extend(given.map(|(name, value)| (name.clone(), Some(value.clone()))));
    Nextest {
        working_directory: project.base.join("ws"),
        environment,
        common_args: vec![],
        filter_args: vec![],
    }
}

fn manifest(name: &str, dependencies: &str) -> String {
    format!(
        "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n{dependencies}\n"
    )
}

// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies REQ-TEST-SCOPE
#[test]
fn cargo_and_nextest_supply_the_packages_the_context_files_and_the_rules() {
    let project = Project::new();
    let root = project.base.join("ws");
    let write = |path: &str, text: &str| project.write(&format!("ws/{path}"), text);
    let rule = "[workspace.metadata.ripple]\nversion = 1\nruntime = [\"tools/schema\"]\n\
                [[workspace.metadata.ripple.rule]]\npaths = [\"notes/**\"]\n\
                filterset = \"none()\"\n\
                [[workspace.metadata.ripple.rule]]\npaths = [\"a/Cargo.toml\"]\n\
                filterset = \"package(a)\"\n";
    let members = "[workspace]\nresolver = \"3\"\nmembers = [\"a\", \"b\", \"c\", \"d\", \"e\"]\n";
    write("Cargo.toml", &format!("{members}{rule}"));
    for (name, dependencies) in [
        ("a", ""),
        ("b", "[dependencies]\na = { path = \"../a\" }"),
        // Through a package outside the root.
        ("c", "[dev-dependencies]\nout = { path = \"../../out\" }"),
        ("d", "[build-dependencies]\nb = { path = \"../b\" }"),
        ("e", ""),
    ] {
        write(&format!("{name}/Cargo.toml"), &manifest(name, dependencies));
        write(&format!("{name}/src/lib.rs"), "#[test] fn runs() {}\n");
    }
    write("d/build.rs", "fn main() {}\n");
    project.write(
        "out/Cargo.toml",
        &(manifest("out", "[dependencies]\na = { path = \"../ws/a\" }") + "[workspace]\n"),
    );
    project.write("out/src/lib.rs", "");
    write(".cargo/config.toml", "[build]\njobs = 2\n");
    write("extra.toml", "[term]\nverbose = false\n");
    write("tools/schema", "1");
    write("a/data.txt", "1");
    write("notes/a.txt", "1");

    let mut nextest = request(&project);
    nextest.common_args = vec!["--config".into(), "extra.toml".into()];
    let suite = nextest.discover().unwrap();
    let read = || {
        let workspace = Workspace::read(&nextest).unwrap();
        let current = CurrentInputs::read(&nextest, &workspace, &root, &BTreeSet::new()).unwrap();
        (workspace, current)
    };
    let capture = |names: &[&str]| {
        let mut inputs = BTreeMap::new();
        for name in names {
            let text = std::fs::read(root.join(name)).unwrap();
            inputs.insert(path(name), Input::Other(ItemHash::new(text).unwrap()));
        }
        WorkspaceSnapshot {
            root: root.clone(),
            workspace: PathBuf::new(),
            inputs,
            baseline_files: BTreeSet::new(),
        }
    };
    let names = ["Cargo.toml", ".cargo/config.toml", "notes/a.txt"];
    let (_, first) = read();
    let expected = [
        "Cargo.toml",
        "Cargo.lock",
        ".cargo/config.toml",
        // Nextest would read it if it existed.
        ".config/nextest.toml",
        "a/Cargo.toml",
        "b/Cargo.toml",
        "c/Cargo.toml",
        "d/Cargo.toml",
        "e/Cargo.toml",
        "extra.toml",
        // `tools/schema` is missing, because its digest does not cover its executable bit.
    ];
    assert_eq!(first.files, paths(&expected));
    let d = &first.packages.0[&PathBuf::from("d")];
    assert_eq!(d.compile_time, ["d/build.rs".into()].into());
    let before = capture(&names);
    let evidence = TestEvidence {
        coverage: TestCoverage::of(&[AttemptCoverage::Recorded(Coverage::default())], &before),
        origin: None,
    };
    let tests = suite.eligible().iter();
    let mut baseline = Baseline {
        path_base: PathBuf::new(),
        context: first.context,
        refresh: Refresh {
            at: 0,
            revision: None,
        },
        inputs: before.inputs.clone(),
        scripts: BuildScripts::default(),
        compiled: BTreeMap::new(),
        links: BTreeMap::new(),
        tests: tests.map(|test| (test.clone(), evidence.clone())).collect(),
    };

    let selected_after = |baseline: &Baseline, after: &WorkspaceSnapshot| {
        let (workspace, current) = read();
        assert_eq!(baseline.context, current.context);
        let before = WorkspaceSnapshot {
            inputs: baseline.inputs.clone(),
            ..after.clone()
        };
        let changes = before.changes_to(after).unwrap();
        let configuration = &workspace.configuration;
        let comparison = Comparison {
            baseline,
            current: &after.inputs,
            changes: &changes,
            context_files: &current.files,
            explained: &configuration.explained(changes.keys()),
            silencing: &configuration.silencing(changes.keys()),
            relinked: &BTreeSet::new(),
            packages: &current.packages,
        };
        let list = || {
            let rules = configuration.matches(&suite, suite.eligible(), changes.keys())?;
            let eligible = suite.eligible().clone();
            Ok::<_, cargo_ripple::config::RuleError>(Listing { eligible, rules })
        };
        let selection = select(comparison, list).unwrap();
        let effects = selection.changes.keys();
        let effects = effects.map(|path| effect(&selection, path.as_path().to_str().unwrap()));
        (effects.collect::<Vec<_>>(), selected(&selection))
    };

    // Comments in the manifest and in Cargo's configuration leave the context equal.
    write("Cargo.toml", &format!("# Why.\n{members}{rule}"));
    write(".cargo/config.toml", "# Why.\n[build]\njobs = 2\n");
    write("notes/a.txt", "2");
    let (effects, tests) = selected_after(&baseline, &capture(&names));
    assert_eq!(effects, ["harmless", "harmless", "tests"]);
    assert_eq!(tests, [""; 0]);

    // The context leaves out the `metadata` tables, so a rule must name a manifest whose tables a
    // build script reads.
    baseline.inputs = capture(&["a/Cargo.toml"]).inputs;
    let metadata = "[package.metadata.schema]\nlevel = 2\n";
    write("a/Cargo.toml", &(manifest("a", "") + metadata));
    let (effects, tests) = selected_after(&baseline, &capture(&["a/Cargo.toml"]));
    assert_eq!(effects, ["harmless"]);
    assert_eq!(tests, ["a runs: rule 1"]);

    baseline.inputs = capture(&["a/data.txt"]).inputs;
    write("a/data.txt", "2");
    let (effects, tests) = selected_after(&baseline, &capture(&["a/data.txt"]));
    assert_eq!(effects, ["packages a b c d out: Unexplained"]);
    assert_eq!(
        tests,
        ["a", "b", "c", "d"].map(|name| format!("{name} runs: Unexplained"))
    );
}

/// A workspace `ws` of the packages `a` and `b`, without dependencies, and what `add` writes there.
fn current_inputs(members: &str, add: impl Fn(&Project)) -> (Project, CurrentInputs) {
    let project = Project::new();
    project.write("ws/Cargo.toml", members);
    for name in ["a", "b"] {
        project.write(&format!("ws/{name}/Cargo.toml"), &manifest(name, ""));
        project.write(&format!("ws/{name}/src/lib.rs"), "");
    }
    add(&project);
    let nextest = request(&project);
    let workspace = Workspace::read(&nextest).unwrap();
    let root = project.base.join("ws");
    let current = CurrentInputs::read(&nextest, &workspace, &root, &BTreeSet::new()).unwrap();
    (project, current)
}

const MEMBERS: &str =
    "[workspace]\nresolver = \"3\"\nmembers = [\"a\", \"b\"]\nexclude = [\"vendor\"]\n";

// @mara verifies ADR-CHANGE-EFFECTS
#[test]
fn a_package_that_replaces_another_reaches_every_local_package() {
    let patch = "[patch.crates-io]\nfound = { path = \"vendor/found\" }\n";
    let found = |project: &Project| {
        project.write("ws/vendor/found/Cargo.toml", &manifest("found", ""));
        project.write("ws/vendor/found/src/lib.rs", "");
    };
    let patched = current_inputs(&format!("{MEMBERS}{patch}"), found);
    let overridden = current_inputs(MEMBERS, |project| {
        found(project);
        project.write("ws/.cargo/config.toml", "paths = [\"vendor/found\"]\n");
    });
    for (_project, current) in [patched, overridden] {
        let changed = path("vendor/found/data.txt");
        let directory = current.packages.directory_of(&changed).unwrap();
        let names = current.packages.with_dependents(directory);
        let names: Vec<_> = names.into_iter().map(|name| name.0.as_str()).collect();
        assert_eq!(names, ["a", "b", "found"]);
        // A remote build script or procedural macro can call it.
        assert_eq!(callers(&current, "vendor/found"), "vendor/found");
    }
}

/// The packages whose compilation can call `<library>/src/lib.rs`.
fn callers(current: &CurrentInputs, library: &str) -> String {
    let file = path(&format!("{library}/src/lib.rs"));
    let found = current
        .packages
        .calling(&file, &BTreeSet::new())
        .into_iter();
    let names: Vec<_> = found.map(|path| path.to_str().unwrap()).collect();
    names.join(" ")
}

// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies REQ-UNCERTAIN-CHANGES
#[test]
fn cargo_names_the_libraries_that_run_at_compile_time() {
    let members = "[workspace]\nresolver = \"3\"\nmembers = [\"*\"]\n";
    let (_project, current) = current_inputs(members, |project| {
        let depends =
            |kind: &str, name: &str| format!("[{kind}]\n{name} = {{ path = \"../{name}\" }}\n");
        let packages = [
            // Renamed and transitive, with a cycle that only tests close.
            (
                "a",
                "[build-dependencies]\nother = { path = \"../lib\", package = \"lib\" }".into(),
            ),
            ("lib", depends("dependencies", "deep")),
            ("deep", depends("dev-dependencies", "a")),
            // Optional, or only for another target.
            (
                "b",
                "[build-dependencies]\noptional = { path = \"../optional\", optional = true }\n"
                    .to_owned()
                    + &depends("target.'cfg(windows)'.build-dependencies", "windows"),
            ),
            ("optional", String::new()),
            ("windows", String::new()),
            (
                "macros",
                "[lib]\nproc-macro = true\n".to_owned()
                    + &depends("dependencies", "parse")
                    + &depends("dev-dependencies", "tested"),
            ),
            ("parse", String::new()),
            ("tested", String::new()),
            // The code of a user of the macro does not run then.
            ("user", depends("dependencies", "macros")),
        ];
        for (name, dependencies) in packages {
            project.write(
                &format!("ws/{name}/Cargo.toml"),
                &manifest(name, &dependencies),
            );
            project.write(&format!("ws/{name}/src/lib.rs"), "");
        }
        project.write("ws/a/build.rs", "fn main() {}\n");
        project.write("ws/b/build.rs", "fn main() {}\n");
    });
    for (library, expected) in [
        ("lib", "a"),
        ("deep", "a"),
        ("optional", "b"),
        ("windows", "b"),
        ("macros", "macros"),
        ("parse", "macros"),
        ("a", ""),
        ("tested", ""),
        ("user", ""),
    ] {
        assert_eq!(callers(&current, library), expected, "{library}");
    }
    // Any package that compiles the file can hold it as part of its library.
    let calling = |file: &str, compiled: &str| {
        let compiled = [Path::new(compiled)].into();
        let found = current.packages.calling(&path(file), &compiled).into_iter();
        found.map(Path::to_owned).collect::<Vec<_>>()
    };
    let [a, macros] = ["a", "macros"].map(PathBuf::from);
    assert_eq!(calling("user/src/lib.rs", "deep"), [a.clone()]);
    assert_eq!(calling("lib/src/lib.rs", "macros"), [a, macros.clone()]);
    assert_eq!(calling("loose.rs", "parse"), [macros]);
    assert!(calling("lib/notes.txt", "deep").is_empty());
}

// @mara verifies ADR-CHANGE-EFFECTS
#[test]
fn a_build_dependency_counts_only_for_a_package_with_a_build_script() {
    let patch = "[patch.crates-io]\nfound = { path = \"vendor/found\" }\n";
    let (_project, current) = current_inputs(&format!("{MEMBERS}{patch}"), |project| {
        let library = "a = { path = \"../a\" }";
        let both = format!("[dependencies]\n{library}\n[build-dependencies]\n{library}\n");
        let without = manifest("b", &both).replace("edition", "build = false\nedition");
        project.write("ws/b/Cargo.toml", &without);
        // Its build script reaches `a` through `b`.
        let through = "[build-dependencies]\nb = { path = \"../../b\" }\n";
        project.write("ws/vendor/found/Cargo.toml", &manifest("found", through));
        project.write("ws/vendor/found/src/lib.rs", "");
        project.write("ws/vendor/found/build.rs", "fn main() {}\n");
    });
    assert_eq!(callers(&current, "a"), "vendor/found");
}

// @mara verifies ADR-CHANGE-EFFECTS
#[test]
fn cargo_names_the_code_that_runs_at_compile_time() {
    let (_project, current) = current_inputs(MEMBERS, |project| {
        let library = manifest("a", "[lib]\nproc-macro = true\npath = \"macros.rs\"");
        project.write("ws/a/Cargo.toml", &library);
        project.write("ws/a/macros.rs", "");
        let script = manifest("b", "").replace("edition", "build = \"../gen.rs\"\nedition");
        project.write("ws/b/Cargo.toml", &script);
        project.write("ws/gen.rs", "fn main() {}\n");
    });
    let package = |name: &str| &current.packages.0[&PathBuf::from(name)];
    assert!(package("a").proc_macro);
    assert_eq!(package("a").compile_time, ["a/macros.rs".into()].into());
    assert!(!package("b").proc_macro);
    assert_eq!(package("b").compile_time, ["gen.rs".into()].into());
}

// @mara verifies ADR-CHANGE-EFFECTS
#[test]
fn the_context_reads_a_cargo_configuration_that_sets_nothing() {
    let (_project, current) = current_inputs(MEMBERS, |project| {
        project.write("ws/.cargo/config.toml", "# Nothing yet.\n");
        project.write("ws/a/.cargo/config.toml", "# Not read from `ws`.\n");
        project.write(".cargo/config.toml", "# Outside the root.\n");
    });
    let read = |name| current.files.contains(&path(name));
    assert!(read(".cargo/config.toml"));
    assert!(!read(".cargo/config"));
    assert!(!read("a/.cargo/config.toml"));
}

// @mara verifies ADR-CHANGE-EFFECTS
#[test]
fn the_executable_bit_of_a_declared_file_counts() {
    let declared = "[workspace.metadata.ripple]\nversion = 1\n\
                    runtime = [\"tools/schema\", \".cargo/config.toml\"]\n";
    let (project, current) = current_inputs(&format!("{MEMBERS}{declared}"), |project| {
        project.write("ws/tools/schema", "1");
        project.write("ws/.cargo/config.toml", "");
    });
    // Cargo reads this file too, and the declaration still wins.
    assert!(paths(&[".cargo/config.toml"]).is_disjoint(&current.files));
    let root = project.base.join("ws");
    let before = WorkspaceSnapshot::capture(&root, None, None, &[]).unwrap();
    let executable = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    std::fs::set_permissions(root.join("tools/schema"), executable).unwrap();
    let after = WorkspaceSnapshot::capture(&root, None, None, &[]).unwrap();

    let nextest = request(&project);
    let workspace = Workspace::read(&nextest).unwrap();
    let context = Context::current(&nextest, &workspace, &root, &BTreeSet::new()).unwrap();
    assert_eq!(context, current.context);
    let mut world = World::new(SOURCE, &[]);
    world.changes = before.changes_to(&after).unwrap();
    world.baseline.inputs = before.inputs;
    world.after.inputs = after.inputs;
    world.context_files = current.files;
    world.packages = current.packages;
    let selection = world.select();
    assert_eq!(effect(&selection, "tools/schema"), "unbounded: Unexplained");
    assert!(matches!(selection.answer, Answer::FullSuite));
}

/// `tool` compiles files of `core`, of the context, and of no package.
// @mara verifies ADR-CHANGE-EFFECTS
// @mara verifies REQ-UNCERTAIN-CHANGES
#[test]
fn a_compiled_file_that_is_no_rust_file_reaches_the_packages_that_compile_it() {
    let hit = "crates/core/template.inc";
    let edits = [hit, "crates/core/table.txt", "Cargo.toml", "notes.txt"];
    let mut world = World::new(SOURCE, &edits.map(|name| (name, Some("2"))));
    world.context_files = [path("Cargo.toml")].into();
    let tool = || BTreeSet::from([PathBuf::from("crates/tool")]);
    world.baseline.compiled = edits.map(|name| (path(name), tool())).into();
    let effects = |world: &World| {
        let comparison = world.comparison();
        let selection = select(comparison, || Err::<Listing, _>(())).unwrap_or_else(|unlisted| {
            let changes = unlisted.changes;
            let answer = Answer::FullSuite;
            Selection { changes, answer }
        });
        edits.map(|name| effect(&selection, name))
    };
    let of_core = "packages app core tool: OutsideFunctions";
    let without_rules = [
        of_core,
        "packages app core tool: Unexplained",
        "unbounded: OutsideFunctions",
        "unbounded: Unexplained",
    ];
    assert_eq!(effects(&world), without_rules);

    // A rule takes nothing from what the build shows.
    world.explained = edits.map(path).into();
    assert_eq!(effects(&world), without_rules);

    // Only `none()` silences data, and only hits show that a file is none.
    world.silencing = silencing(&edits);
    assert_eq!(effects(&world), [of_core, "tests", "harmless", "tests"]);
    let changes = select(world.comparison(), || Err::<Listing, _>(()));
    let changes = changes.unwrap_err().changes;
    let silenced = edits.map(|name| !changes[&path(name)].silenced_by.is_empty());
    assert_eq!(silenced, [false, true, true, true]);
}
