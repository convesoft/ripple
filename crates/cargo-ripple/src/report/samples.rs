//! Writes a sample of every variant and code of every report to `tests/reports.json`. The Node API
//! must accept each one, so its types cannot miss a change here.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use serde_json::{Value as Json, json};

use super::{Content, Failure, FailureCode, Outcome, PreviousBaseline, Report, Usage};
use crate::PackageName;
use crate::baseline::{Differences, Gap, InputName, Mismatch, Relation, Value};
use crate::build::ArtifactId;
use crate::capabilities::{Capabilities, Formats};
use crate::collect::{
    Cause as Stopped, Collected, CollectionResult, Findings, Loss, Stored, TestName,
};
use crate::items::SourcePath;
use crate::items::workspace::{InputChange, PathBaseMismatch};
use crate::nextest::{TestBinaryId, TestId};
use crate::run::{Ran, Results};
use crate::select::{Change, FullSuite, Selected, SelectedTest, Selection, Silenced, TestReason};
use crate::selection::{Cause, Effect, PathEffect};
use crate::status::{
    Commit, Evidence, Input, Problem, Program, Reasons, RefreshPoint, State, Status, TestGaps,
};

const REPORTS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/reports.json");

/// One value for each variant. A new variant does not compile until it has a line here.
macro_rules! every {
    ($type:ty { $($variant:pat => $value:expr),+ $(,)? }) => {{
        let _ = |value: &$type| match value {
            $($variant => {})+
        };
        vec![$($value),+]
    }};
    ($type:ident: $($variant:ident),+ $(,)?) => {
        every!($type { $($type::$variant => $type::$variant),+ })
    };
}

fn outcomes() -> Vec<Outcome> {
    let codes = every!(
        FailureCode: InvalidRequest, Error, Refused, TestsFailed, NoSafeSelection
    );
    every!(Outcome {
        Outcome::Success => vec![Outcome::Success],
        Outcome::Failed(_) => codes.into_iter().map(Outcome::Failed).collect(),
    })
    .concat()
}

fn text(name: &str) -> String {
    name.to_owned()
}

fn test_name() -> TestName {
    TestName {
        package: text("app"),
        binary: text("app::api"),
        test: text("reads"),
    }
}

fn gaps() -> Vec<&'static str> {
    let gaps = every!(Gap: NoProfile, UnusableProfile, LostHits, UnresolvedSource, OutsideRoot);
    gaps.into_iter().map(Gap::code).collect()
}

fn artifacts() -> Vec<ArtifactId> {
    let package = || PackageName(text("app"));
    let target = || text("app");
    every!(ArtifactId {
        ArtifactId::Test(_) => ArtifactId::Test(TestBinaryId {
            package: package(),
            nextest_id: text("app::api"),
        }),
        ArtifactId::Executable { .. } => ArtifactId::Executable {
            package: package(),
            target: target(),
        },
        ArtifactId::Example { .. } => ArtifactId::Example {
            package: package(),
            target: target(),
        },
    })
}

fn reasons() -> Reasons {
    let value = || Some(Value::Text(text("ci")));
    let mismatch = |baseline, current| Mismatch {
        input: InputName::NextestProfile,
        baseline,
        current,
    };
    Reasons::of(&Differences {
        path_base: Some(PathBaseMismatch {
            before: PathBuf::new(),
            after: "app".into(),
        }),
        inputs: vec![mismatch(value(), None), mismatch(None, value())],
    })
}

fn commits() -> Vec<Commit> {
    let relations = every!(Relation {
        Relation::Same => Relation::Same,
        Relation::Ancestor { .. } => Relation::Ancestor { distance: Some(2) },
        Relation::Descendant { .. } => Relation::Descendant { distance: None },
        Relation::Diverged => Relation::Diverged,
        Relation::Unknown => Relation::Unknown,
    });
    let commit = |relation| Commit {
        revision: "a".repeat(40),
        relation,
    };
    relations.into_iter().map(commit).collect()
}

fn evidence() -> Evidence {
    Evidence {
        identity: "b".repeat(64),
        format: 1,
        path_base: text("app"),
        current_revision: Some("a".repeat(40)),
        refresh: RefreshPoint {
            at: 1_800_000_000,
            age_seconds: 60,
            commit: commits().pop(),
        },
        origins: commits(),
        context: vec![Input {
            input: text("nextest-profile"),
            value: text("default"),
        }],
        gaps: vec![TestGaps {
            package: text("app"),
            binary: text("app::api"),
            test: text("reads"),
            gaps: gaps(),
        }],
        programs: artifacts().iter().map(Program::of).collect(),
    }
}

/// A baseline without Git.
fn bare_evidence() -> Evidence {
    let mut evidence = evidence();
    evidence.current_revision = None;
    evidence.refresh.commit = None;
    evidence.origins.clear();
    evidence
}

fn causes() -> BTreeSet<Cause> {
    let causes = every!(
        Cause: Unparsed, OutsideFunctions, AddedFunction, Resolution, CompileTime, AttributeMacro,
        LocalDeclaration, Position, Unexplained,
    );
    causes.into_iter().collect()
}

fn changes() -> Vec<Change> {
    let path = SourcePath::new("app/src/lib.rs").unwrap();
    let package = PackageName(text("app"));
    let programs = artifacts();
    let test = TestId {
        binary: TestBinaryId {
            package: package.clone(),
            nextest_id: text("app::api"),
        },
        name: text("reads"),
    };
    let effects = every!(Effect<'_> {
        Effect::Harmless => Effect::Harmless,
        Effect::Tests => Effect::Tests,
        Effect::Packages { .. } => Effect::Packages {
            causes: causes(),
            packages: BTreeSet::from([&package]),
        },
        Effect::Unbounded { .. } => Effect::Unbounded { causes: causes() },
    });
    let kinds = every!(InputChange {
        InputChange::Added(_) => InputChange::Added(None),
        InputChange::Removed(_) => InputChange::Removed(None),
        InputChange::Modified(_) => InputChange::Modified(None),
    });
    let change = |(effect, kind)| {
        let effect = PathEffect {
            effect,
            covering: BTreeSet::from([&test]),
            programs: programs.iter().collect(),
            only_scripts: false,
            relinked: false,
            silenced_by: &[],
        };
        Change::of((&&path, &(kind, effect)))
    };
    // There are more effects than kinds.
    effects
        .into_iter()
        .zip(kinds.iter().cycle())
        .map(change)
        .collect()
}

fn selected(selection: Option<Selection>, identity: bool, changed: bool) -> Selected {
    Selected {
        baseline: text("/ws/target/ripple/baseline.sqlite"),
        identity: identity.then(|| "b".repeat(64)),
        selection,
        changes: changed.then(changes),
        silenced: changed.then(silenced),
    }
}

fn silenced() -> Vec<Silenced> {
    vec![Silenced {
        path: text("app/src/guide.md"),
        rules: vec![text("workspace.metadata.ripple.rule[1]")],
    }]
}

fn tests() -> Selection {
    let path = || text("app/src/lib.rs");
    let mut reasons = every!(TestReason {
        TestReason::ChangedItem { .. } => TestReason::ChangedItem {
            path: path(),
            items: vec![text("read")],
        },
        TestReason::ChangedFile { .. } => TestReason::ChangedFile { path: path() },
        TestReason::UncertainChange { .. } => TestReason::UncertainChange {
            path: path(),
            cause: Cause::Resolution.code(),
        },
        TestReason::PathRule { .. } => TestReason::PathRule {
            rule: text("workspace.metadata.ripple.rule[0]"),
            paths: vec![path()],
        },
        TestReason::NewTest => TestReason::NewTest,
        TestReason::CoverageGap { .. } => TestReason::CoverageGap { gaps: gaps() },
    });
    reasons.extend(
        causes()
            .into_iter()
            .map(|cause| TestReason::UncertainChange {
                path: path(),
                cause: cause.code(),
            }),
    );
    let test = test_name();
    Selection::Tests {
        tests: vec![SelectedTest { test, reasons }],
    }
}

/// Every selection with what `decide` has found out by then.
fn selections() -> Vec<Selected> {
    let mut found: Vec<_> = every!(Selection {
        Selection::Tests { .. } => selected(Some(tests()), true, true),
        Selection::FullSuite(_) => selected(
            Some(Selection::FullSuite(FullSuite::MissingBaseline)), false, false,
        ),
    });
    let nothing = Selection::Tests { tests: Vec::new() };
    found.push(selected(Some(nothing), true, true));
    let suites = every!(FullSuite {
        FullSuite::MissingBaseline => (FullSuite::MissingBaseline, false, false),
        FullSuite::IncompatibleBaseline { .. } => (
            FullSuite::IncompatibleBaseline { reasons: reasons() }, true, false,
        ),
        FullSuite::OtherFormat => (FullSuite::OtherFormat, false, false),
        FullSuite::UnboundedChange => (FullSuite::UnboundedChange, true, true),
    });
    found.extend(suites.into_iter().map(|(suite, identity, changed)| {
        selected(Some(Selection::FullSuite(suite)), identity, changed)
    }));
    found
}

/// What an error leaves of a selection.
fn unselected() -> [Selected; 3] {
    [(false, false), (true, false), (true, true)]
        .map(|(identity, changed)| selected(None, identity, changed))
}

fn failure(code: FailureCode) -> Failure {
    Failure {
        code,
        reason: text("the reason"),
        recovery: text("The recovery."),
        previous_baseline: PreviousBaseline::Intact,
    }
}

/// What a refresh found: nothing, an unbounded change beside a silenced file, or another context.
fn findings() -> [Findings; 3] {
    let paths = Findings {
        paths: vec![text("shared.txt")],
        silenced: silenced(),
        ..Findings::default()
    };
    let reasons = Findings {
        reasons: reasons().as_slice().to_vec(),
        ..Findings::default()
    };
    [Findings::default(), paths, reasons]
}

fn stored(evidence: Evidence) -> Box<Stored> {
    Box::new(Stored {
        tests: 3,
        ran: 1,
        retained: 2,
        removed: vec![test_name()],
        losses: vec![Loss {
            test: test_name(),
            attempt: 1,
            reason: text("the reason"),
        }],
        evidence,
    })
}

fn stopped() -> Vec<Stopped> {
    let paths = || vec![text("shared.txt")];
    let names = || vec![test_name()];
    every!(Stopped {
        Stopped::Interrupted => Stopped::Interrupted,
        Stopped::InvalidWorkspace => Stopped::InvalidWorkspace,
        Stopped::UnreadableCheckout => Stopped::UnreadableCheckout,
        Stopped::SetupFailed => Stopped::SetupFailed,
        Stopped::UnknownInputs => Stopped::UnknownInputs,
        Stopped::BuildFailed => Stopped::BuildFailed,
        Stopped::DiscoveryFailed => Stopped::DiscoveryFailed,
        Stopped::RunFailed => Stopped::RunFailed,
        Stopped::StorageFailed => Stopped::StorageFailed,
        Stopped::DirtyCheckout { .. } => Stopped::DirtyCheckout { paths: paths() },
        Stopped::ConflictingReport => Stopped::ConflictingReport,
        Stopped::NoTests => Stopped::NoTests,
        Stopped::ChangedInputs { .. } => Stopped::ChangedInputs {
            paths: paths(),
            inputs: vec![text("revision")],
        },
        Stopped::MissingResults { .. } => Stopped::MissingResults {
            missing: names(),
            unexpected: names(),
            unaccounted: names(),
        },
        Stopped::NoUsableCoverage => Stopped::NoUsableCoverage,
        Stopped::ReplacedBaseline => Stopped::ReplacedBaseline,
        Stopped::UnreadableBaseline => Stopped::UnreadableBaseline,
        Stopped::MissingBaseline => Stopped::MissingBaseline,
        Stopped::HiddenTests { .. } => Stopped::HiddenTests { hidden: names() },
        Stopped::TestsFailed { .. } => Stopped::TestsFailed { failed: names() },
    })
}

/// Each function adds what its report can say with one outcome. A new [`FailureCode`] does not
/// compile until each of them has decided about it.
#[derive(Default)]
struct Samples(Vec<Json>);

impl Samples {
    fn add<C: Content>(&mut self, report: &Report<C>) {
        self.0.push(json!({
            "exit_status": report.outcome().exit_status(),
            "report": report,
        }));
    }

    fn success(&mut self, content: impl Content) {
        self.add(&Report::success(content));
    }

    fn failed<C: Content>(&mut self, code: FailureCode, content: Option<C>) {
        self.add(&Report::failed(failure(code), content));
    }

    fn capabilities(&mut self, outcome: Outcome) {
        use FailureCode::{Error, InvalidRequest, NoSafeSelection, Refused, TestsFailed};
        match outcome {
            Outcome::Success => self.success(Capabilities {
                release: "0.0.0",
                build: format!("sha256:{}", "c".repeat(64)),
                operations: &["status"],
                features: &["child-coverage"],
                formats: Formats {
                    configuration: 1,
                    database: 1,
                    exit_status: 1,
                    reports: BTreeMap::from([("status", 1)]),
                },
            }),
            Outcome::Failed(Error) => self.failed::<Capabilities>(Error, None),
            Outcome::Failed(InvalidRequest | Refused | TestsFailed | NoSafeSelection) => {}
        }
    }

    fn status(&mut self, outcome: Outcome) {
        use FailureCode::{Error, InvalidRequest, NoSafeSelection, Refused, TestsFailed};
        let status = |state| Status {
            baseline: text("/ws/target/ripple/baseline.sqlite"),
            state,
        };
        match outcome {
            Outcome::Success => {
                let states = every!(State {
                    State::Missing => State::Missing,
                    State::Usable(_) => State::Usable(Box::new(evidence())),
                    State::Incompatible { .. } => State::Incompatible {
                        reasons: reasons(),
                        evidence: Box::new(evidence()),
                    },
                    // Each problem is an error.
                    State::Unreadable(_) => State::Usable(Box::new(bare_evidence())),
                });
                for state in states {
                    self.success(status(state));
                }
            }
            Outcome::Failed(Error) => {
                let problems = every!(Problem {
                    Problem::Inaccessible => Problem::Inaccessible,
                    Problem::NotABaseline => Problem::NotABaseline,
                    Problem::OtherFormat { .. } => Problem::OtherFormat { format: 3 },
                    Problem::Damaged => Problem::Damaged,
                    Problem::Unsettled => Problem::Unsettled,
                });
                for problem in problems {
                    self.failed(Error, Some(status(State::Unreadable(problem))));
                }
                let previous = every!(PreviousBaseline: Intact, Absent, Unverified);
                for previous_baseline in previous {
                    let failure = Failure {
                        previous_baseline,
                        ..failure(Error)
                    };
                    self.add(&Report::<Status>::failed(failure, None));
                }
            }
            Outcome::Failed(InvalidRequest | Refused | TestsFailed | NoSafeSelection) => {}
        }
    }

    fn select(&mut self, outcome: Outcome) {
        use FailureCode::{Error, InvalidRequest, NoSafeSelection, Refused, TestsFailed};
        let is_safe =
            |selected: &Selected| matches!(selected.selection, Some(Selection::Tests { .. }));
        match outcome {
            Outcome::Success => {
                for selected in selections().into_iter().filter(is_safe) {
                    self.success(selected);
                }
            }
            Outcome::Failed(NoSafeSelection) => {
                for selected in selections().into_iter().filter(|found| !is_safe(found)) {
                    self.failed(NoSafeSelection, Some(selected));
                }
            }
            Outcome::Failed(Error) => {
                for selected in unselected() {
                    self.failed(Error, Some(selected));
                }
                self.failed::<Selected>(Error, None);
            }
            Outcome::Failed(InvalidRequest | Refused | TestsFailed) => {}
        }
    }

    fn run(&mut self, outcome: Outcome) {
        use FailureCode::{Error, InvalidRequest, NoSafeSelection, Refused, TestsFailed};
        let names = || vec![test_name()];
        match outcome {
            Outcome::Success => {
                for selected in selections() {
                    let results = Results {
                        executed: 3,
                        ..Results::default()
                    };
                    self.success(Ran { selected, results });
                }
            }
            Outcome::Failed(TestsFailed) => {
                for selected in selections() {
                    let results = Results {
                        executed: 3,
                        failed: names(),
                        missing: names(),
                        unexpected: names(),
                    };
                    self.failed(TestsFailed, Some(Ran { selected, results }));
                }
            }
            Outcome::Failed(Error) => {
                for selected in selections() {
                    // With a failed test, the outcome would be `tests-failed`.
                    let results = Results {
                        executed: 3,
                        failed: Vec::new(),
                        missing: names(),
                        unexpected: names(),
                    };
                    self.failed(Error, Some(Ran { selected, results }));
                }
                for selected in unselected() {
                    let results = Results::default();
                    self.failed(Error, Some(Ran { selected, results }));
                }
                self.failed::<Ran>(Error, None);
            }
            Outcome::Failed(InvalidRequest | Refused | NoSafeSelection) => {}
        }
    }

    fn collect(&mut self, outcome: Outcome) {
        for findings in findings() {
            let collected = |result| Collected {
                baseline: text("/ws/target/ripple/baseline.sqlite"),
                findings: findings.clone(),
                result,
            };
            match outcome {
                Outcome::Success => {
                    let results = every!(CollectionResult {
                        CollectionResult::NewCoverage(_) => {
                            CollectionResult::NewCoverage(stored(evidence()))
                        },
                        CollectionResult::UnchangedCoverage(_) => {
                            CollectionResult::UnchangedCoverage(stored(bare_evidence()))
                        },
                        // Each cause is a failure.
                        CollectionResult::NotStored(_) => {
                            CollectionResult::NewCoverage(stored(bare_evidence()))
                        },
                    });
                    for result in results {
                        self.success(collected(result));
                    }
                }
                Outcome::Failed(code) => {
                    let causes = stopped().into_iter();
                    for cause in causes.filter(|cause| cause.contract().1 == code) {
                        self.failed(code, Some(collected(CollectionResult::NotStored(cause))));
                    }
                }
            }
        }
        if outcome == Outcome::Failed(FailureCode::Error) {
            self.failed::<Collected>(FailureCode::Error, None);
        }
    }

    fn usage(&mut self, outcome: Outcome) {
        let usage = Usage::invalid(text("the reason"), text("The recovery."));
        if usage.outcome() == outcome {
            self.add(&usage);
        }
    }
}

/// Whether `file` holds `current`. Only the value `1` of `RIPPLE_WRITE_SAMPLES` replaces the file.
fn is_current(file: &Path, current: &str, write: Option<&OsStr>) -> bool {
    if write.is_some_and(|value| value == "1") {
        std::fs::write(file, current).unwrap();
    }
    std::fs::read_to_string(file).is_ok_and(|stored| stored == current)
}

#[test]
fn only_an_explicit_request_replaces_the_samples() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("reports.json");
    std::fs::write(&file, "stale").unwrap();
    for value in [None, Some(""), Some("0"), Some("true")] {
        assert!(!is_current(&file, "current", value.map(OsStr::new)));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "stale");
    }
    assert!(is_current(&file, "current", Some(OsStr::new("1"))));
}

/// `RIPPLE_WRITE_SAMPLES=1` writes the file.
// @mara verifies ADR-NODE-API
#[test]
fn the_samples_for_other_languages_are_current() {
    let mut samples = Samples::default();
    for outcome in outcomes() {
        let before = samples.0.len();
        samples.capabilities(outcome);
        samples.status(outcome);
        samples.select(outcome);
        samples.run(outcome);
        samples.collect(outcome);
        samples.usage(outcome);
        assert!(samples.0.len() > before, "no report has {outcome:?}");
    }

    // One line for each report keeps a difference readable.
    let lines: Vec<_> = samples.0.iter().map(Json::to_string).collect();
    let current = format!("[\n{}\n]\n", lines.join(",\n"));
    let write = std::env::var_os("RIPPLE_WRITE_SAMPLES");
    assert!(
        is_current(Path::new(REPORTS), &current, write.as_deref()),
        "A report changed. If its fields or codes changed, change its version as well. Run this \
         test with RIPPLE_WRITE_SAMPLES=1, then update packages/ripple/src/reports.ts."
    );
}
