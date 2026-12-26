//! Reports which tests a change affects, or why the full suite must run. Nothing here decides that.

use std::fmt;
use std::io;
use std::path::Path;

use serde::Serialize;

use crate::baseline::fit::FitError;
use crate::collect::TestName;
use crate::config::{Configuration, RuleError, RuleMatch};
use crate::decision::{Answer, Changes, Decision, Fallback, Stop, decide};
use crate::items::SourcePath;
use crate::items::workspace::InputChange;
use crate::nextest::{DiscoveryError, Nextest};
use crate::process::Watch;
use crate::report::{Content, Failure, FailureCode, PreviousBaseline, Report, listed};
use crate::selection::{Cause, Effect, PathEffect, Reason};
use crate::status::{Program, Reasons as Incompatibility};

/// Only [`select`] makes one and puts it into a report, so the outcome always fits the selection.
// @mara implements REQ-SELECTION-REPORT
// @mara implements ADR-SELECT-REPORT
#[derive(Debug, Serialize)]
#[non_exhaustive]
pub struct Selected {
    /// The file that was looked for.
    pub baseline: String,
    /// `None` unless a baseline was read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub identity: Option<String>,
    /// `None` for an error.
    #[serde(flatten)]
    pub selection: Option<Selection>,
    /// `None` unless the inputs were compared.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changes: Option<Vec<Change>>,
    /// Present with `changes`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub silenced: Option<Vec<Silenced>>,
}

#[derive(Debug, Serialize)]
#[serde(tag = "selection", rename_all = "kebab-case")]
pub enum Selection {
    /// An empty list means that no eligible test is affected.
    Tests {
        tests: Vec<SelectedTest>,
    },
    FullSuite(FullSuite),
}

#[derive(Debug, Serialize)]
#[serde(tag = "cause", rename_all = "kebab-case")]
pub enum FullSuite {
    MissingBaseline,
    /// The reasons are those that `status` reports.
    IncompatibleBaseline {
        reasons: Incompatibility,
    },
    OtherFormat,
    UnboundedChange,
}

#[derive(Debug, Serialize)]
pub struct SelectedTest {
    #[serde(flatten)]
    pub test: TestName,
    pub reasons: Vec<TestReason>,
}

#[derive(Debug, Serialize)]
#[serde(tag = "reason", rename_all = "kebab-case")]
pub enum TestReason {
    ChangedItem {
        path: String,
        items: Vec<String>,
    },
    ChangedFile {
        path: String,
    },
    UncertainChange {
        path: String,
        cause: &'static str,
    },
    PathRule {
        /// The TOML path of the rule, such as `workspace.metadata.ripple.rule[0]`.
        rule: String,
        paths: Vec<String>,
    },
    NewTest,
    CoverageGap {
        gaps: Vec<&'static str>,
    },
}

/// Both lists are present for every effect. One that does not apply is empty.
#[derive(Debug, Serialize)]
pub struct Change {
    /// From the reported root.
    pub path: String,
    pub change: &'static str,
    pub effect: &'static str,
    pub causes: Vec<&'static str>,
    pub packages: Vec<String>,
    /// How many stored tests have hits in the path.
    pub covering_tests: usize,
    /// The programs that those tests ran.
    pub programs: Vec<Program>,
}

/// A changed file on which the build depends, but whose rules keep packages or the full suite out
/// of the selection.
// @mara implements REQ-INPUT-RULES
// @mara implements ADR-SELECT-REPORT
#[derive(Clone, Debug, Serialize)]
pub struct Silenced {
    /// From the reported root.
    pub path: String,
    /// The TOML path of each rule that matches the file. All have the filterset `none()`.
    pub rules: Vec<String>,
}

impl Content for Selected {
    const NAME: &'static str = "select";
    const VERSION: u32 = 1;
}

/// Select the affected tests of the suite that `nextest` requests, with the baseline at `path` or
/// at its usual place. This can build the tests, but it runs none.
// @mara implements REQ-READ-ONLY
// @mara implements ADR-NODE-API
pub fn select(nextest: &Nextest, path: Option<&Path>) -> Report<Selected> {
    let watch = match Watch::start() {
        Ok(watch) => watch,
        Err(error) => return Report::failed(unwatched("selection", &error), None),
    };
    let failed = |failure, content| {
        let failure = interrupted(failure, &watch, "selection", "Select again.");
        Report::failed(failure, content)
    };
    match decide(nextest, path, describe) {
        Ok((content, None)) => Report::success(content),
        Ok((content, Some(failure))) => failed(failure, Some(content)),
        Err(error) => failed(undecided(&error), None),
    }
}

/// The failure if nothing would stop the tools after a signal. `what` was about to start.
pub(crate) fn unwatched(what: &str, error: &io::Error) -> Failure {
    Failure {
        code: FailureCode::Error,
        reason: format!("cannot prepare the {what}: {error}"),
        recovery: "Try again.".into(),
        previous_baseline: PreviousBaseline::Unverified,
    }
}

/// Name the signal that stopped `what`. It also makes the tools fail, and that is not the cause.
// @mara implements ADR-INTERRUPTION
pub(crate) fn interrupted(failure: Failure, watch: &Watch, what: &str, recovery: &str) -> Failure {
    match (failure.code, watch.received()) {
        (FailureCode::Error, Some(signal)) => Failure {
            reason: format!("{signal} stopped the {what}"),
            recovery: recovery.into(),
            ..failure
        },
        _ => failure,
    }
}

/// The failure if not even the place of the baseline is known.
pub(crate) fn undecided(error: &FitError) -> Failure {
    Failure {
        code: FailureCode::Error,
        reason: error.to_string(),
        recovery: error.recovery().into(),
        previous_baseline: PreviousBaseline::Unverified,
    }
}

/// What `select` reports. The failure says why there is no selection.
pub(crate) fn describe(decision: Decision<'_>) -> (Selected, Option<Failure>) {
    let previous_baseline = match (&decision.identity, &decision.answer) {
        (Some(_), _) => PreviousBaseline::Intact,
        (None, Ok(Answer::FullSuite(Fallback::MissingBaseline))) => PreviousBaseline::Absent,
        (None, _) => PreviousBaseline::Unverified,
    };
    let failed = |code, (reason, recovery)| {
        Some(Failure {
            code,
            reason,
            recovery,
            previous_baseline,
        })
    };
    let baseline = decision.file.display().to_string();
    let (selection, failure) = match decision.answer {
        Ok(Answer::Tests {
            tests,
            rules,
            configuration,
        }) => {
            let tests = tests.iter().map(|(test, reasons)| {
                let reasons = reasons.as_slice().iter();
                SelectedTest {
                    test: TestName::of(test),
                    reasons: reasons
                        .map(|reason| TestReason::of(reason, &rules, configuration))
                        .collect(),
                }
            });
            let tests = tests.collect();
            (Some(Selection::Tests { tests }), None)
        }
        Ok(Answer::FullSuite(fallback)) => {
            let texts = explain_fallback(&fallback, &baseline, decision.changes.as_ref());
            let suite = Selection::FullSuite(FullSuite::of(&fallback));
            (Some(suite), failed(FailureCode::NoSafeSelection, texts))
        }
        Err(stop) => (None, failed(FailureCode::Error, explain_stop(&stop))),
    };
    let changes = decision.changes.as_ref();
    let content = Selected {
        baseline,
        identity: decision.identity.map(|identity| identity.to_string()),
        selection,
        changes: changes.map(|changes| changes.iter().map(Change::of).collect()),
        silenced: changes.map(|changes| {
            let effects = changes.iter().map(|(path, (_, effect))| (*path, effect));
            Silenced::among(effects)
        }),
    };
    (content, failure)
}

/// The reason for the full suite, and what the caller can do next.
fn explain_fallback(
    fallback: &Fallback,
    file: &str,
    changes: Option<&Changes<'_>>,
) -> (String, String) {
    let collect = "To select tests again, collect a new baseline";
    let (reason, next) = match fallback {
        Fallback::MissingBaseline => (
            format!("there is no baseline at {file}"),
            "To select tests, collect a baseline first",
        ),
        Fallback::OtherFormat(error) => (error.reason(), error.recovery()),
        Fallback::Incompatible(differences) => {
            let reasons = Incompatibility::of(differences);
            let reasons = reasons.as_slice().iter();
            let reasons: Vec<_> = reasons.map(|reason| &*reason.explanation).collect();
            let reason = format!("the baseline does not fit: {}", reasons.join("; "));
            (reason, collect)
        }
        Fallback::UnboundedChange => {
            let changes = changes.into_iter().flatten();
            let unbounded = changes.filter(|(_, (_, found))| found.is_unbounded());
            let paths = listed(unbounded.map(|(path, _)| text(path)));
            (
                format!("Ripple cannot tell which tests these changes affect: {paths}"),
                "To select tests again, collect a new baseline, or add a path rule that names \
                 the tests these files affect",
            )
        }
    };
    (reason, format!("Run the full suite. {next}."))
}

pub(crate) fn explain_stop(stop: &Stop) -> (String, String) {
    let (reason, recovery) = match stop {
        Stop::Unreadable(error) => return (error.reason(), format!("{}.", error.recovery())),
        Stop::Unknown(error) => (error.to_string(), error.recovery()),
        Stop::Moved(error) => (error.to_string(), "Try again."),
        Stop::Discovery(DiscoveryError::Conflict(error))
        | Stop::Rule(RuleError {
            source: DiscoveryError::Conflict(error),
            ..
        }) => (
            error.to_string(),
            "Change `store.dir` in the nextest configuration, or name another file with \
             `--baseline`, then try again.",
        ),
        Stop::Discovery(error) => (
            error.to_string(),
            "Correct the build, the suite, or its options, then try again.",
        ),
        Stop::Rule(error) => (
            error.to_string(),
            "Correct the filterset of the rule, then try again.",
        ),
    };
    (reason, recovery.into())
}

fn text(path: &SourcePath) -> String {
    path.as_path().display().to_string()
}

impl FullSuite {
    fn of(fallback: &Fallback) -> Self {
        match fallback {
            Fallback::MissingBaseline => Self::MissingBaseline,
            Fallback::OtherFormat(_) => Self::OtherFormat,
            Fallback::Incompatible(differences) => Self::IncompatibleBaseline {
                reasons: Incompatibility::of(differences),
            },
            Fallback::UnboundedChange => Self::UnboundedChange,
        }
    }

    fn code(&self) -> &'static str {
        match self {
            Self::MissingBaseline => "missing-baseline",
            Self::IncompatibleBaseline { .. } => "incompatible-baseline",
            Self::OtherFormat => "other-format",
            Self::UnboundedChange => "unbounded-change",
        }
    }
}

impl TestReason {
    fn of(reason: &Reason<'_>, rules: &[RuleMatch], configuration: &Configuration) -> Self {
        match reason {
            Reason::ChangedItem { path, items } => Self::ChangedItem {
                path: text(path),
                items: items.iter().map(|id| id.qualified_name.clone()).collect(),
            },
            Reason::ChangedFile { path } => Self::ChangedFile { path: text(path) },
            Reason::UncertainChange { path, cause } => Self::UncertainChange {
                path: text(path),
                cause: cause.code(),
            },
            Reason::PathRule { matched } => {
                let RuleMatch { rule, paths, .. } = &rules[*matched];
                Self::PathRule {
                    rule: configuration.rules[*rule].field.clone(),
                    paths: paths.iter().map(text).collect(),
                }
            }
            Reason::NewTest => Self::NewTest,
            Reason::CoverageGap { gaps } => Self::CoverageGap {
                gaps: gaps.as_set().iter().map(|gap| gap.code()).collect(),
            },
        }
    }
}

impl Cause {
    /// The stable code in the report.
    // @mara implements ADR-SELECT-REPORT
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::Unparsed => "unparsed",
            Self::OutsideFunctions => "outside-functions",
            Self::AddedFunction => "added-function",
            Self::Resolution => "resolution",
            Self::CompileTime => "compile-time",
            Self::AttributeMacro => "attribute-macro",
            Self::LocalDeclaration => "local-declaration",
            Self::Position => "position",
            Self::Unexplained => "unexplained",
        }
    }
}

impl Silenced {
    pub(crate) fn among<'a>(
        changes: impl Iterator<Item = (&'a SourcePath, &'a PathEffect<'a>)>,
    ) -> Vec<Self> {
        let silenced = changes.filter(|(_, effect)| !effect.silenced_by.is_empty());
        let silenced = silenced.map(|(path, effect)| Self {
            path: text(path),
            rules: effect.silenced_by.to_vec(),
        });
        silenced.collect()
    }
}

impl Change {
    // @mara implements ADR-SELECT-REPORT
    pub(crate) fn of(
        (path, (change, found)): (&&SourcePath, &(&InputChange, PathEffect<'_>)),
    ) -> Self {
        let none = Default::default();
        let (effect, causes, packages) = match &found.effect {
            Effect::Harmless => ("harmless", None, none),
            Effect::Tests => ("tests", None, none),
            Effect::Packages { causes, packages } => {
                let packages = packages.iter().map(|package| package.0.clone());
                ("packages", Some(causes), packages.collect())
            }
            Effect::Unbounded { causes } => ("unbounded", Some(causes), none),
        };
        Self {
            path: text(path),
            change: match change {
                InputChange::Added(_) => "added",
                InputChange::Removed(_) => "removed",
                InputChange::Modified(_) => "modified",
            },
            effect,
            causes: causes
                .into_iter()
                .flatten()
                .map(|cause| cause.code())
                .collect(),
            packages,
            covering_tests: found.covering.len(),
            programs: found.programs.iter().map(|id| Program::of(id)).collect(),
        }
    }
}

impl fmt::Display for Selected {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "baseline: {}", self.baseline)?;
        for change in self.changes.iter().flatten() {
            write!(f, "\n{}: {} ({}", change.change, change.path, change.effect)?;
            if !change.causes.is_empty() {
                write!(f, ": {}", change.causes.join(", "))?;
            }
            f.write_str(")")?;
        }
        for silenced in self.silenced.iter().flatten() {
            write!(f, "\n{silenced}")?;
        }
        match &self.selection {
            // The failure on standard error says why.
            None => Ok(()),
            Some(Selection::FullSuite(suite)) => {
                write!(f, "\nselection: full suite ({})", suite.code())
            }
            Some(Selection::Tests { tests }) => {
                write!(f, "\nselected tests: {}", tests.len())?;
                for SelectedTest { test, reasons } in tests {
                    let reasons: Vec<_> = reasons.iter().map(ToString::to_string).collect();
                    let TestName { binary, test, .. } = test;
                    write!(f, "\n  {binary} {test}: {}", reasons.join(", "))?;
                }
                Ok(())
            }
        }
    }
}

impl fmt::Display for Silenced {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "silenced: {} ({})", self.path, self.rules.join(", "))
    }
}

impl fmt::Display for TestReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ChangedItem { path, items } => write!(f, "{} in {path}", listed(items)),
            Self::ChangedFile { path } => f.write_str(path),
            Self::UncertainChange { path, cause } => write!(f, "{path} ({cause})"),
            Self::PathRule { paths, .. } => write!(f, "rule for {}", listed(paths)),
            Self::NewTest => f.write_str("new test"),
            Self::CoverageGap { gaps } => write!(f, "coverage gap ({})", gaps.join(", ")),
        }
    }
}
