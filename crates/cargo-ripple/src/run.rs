//! Runs the tests that `select` names, or the full suite without a safe selection, and reports
//! what ran. The baseline stays as it is.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::ExitStatus;

use serde::Serialize;

use crate::baseline::fit::FitError;
use crate::collect::TestName;
use crate::collection::{CollectError, execute};
use crate::config::Workspace;
use crate::decision::{Answer, Stop, decide, list};
use crate::nextest::{DiscoveryError, Nextest, TestId, TestPlan, TestSuite};
use crate::process::Watch;
use crate::report::{Content, Failure, FailureCode, PreviousBaseline, Report, listed};
use crate::select::{self, Selected};

/// Only [`run`] makes one and puts it into a report, so the outcome always fits the results.
// @mara implements ADR-RUN-REPORT
#[derive(Debug, Serialize)]
#[non_exhaustive]
pub struct Ran {
    /// What `select` reports for the same inputs.
    #[serde(flatten)]
    pub selected: Selected,
    #[serde(flatten)]
    pub results: Results,
}

#[derive(Debug, Default, Serialize)]
pub struct Results {
    /// How many tests nextest reported as run.
    pub executed: usize,
    pub failed: Vec<TestName>,
    /// The planned tests without a result.
    pub missing: Vec<TestName>,
    /// The tests that ran outside the plan.
    pub unexpected: Vec<TestName>,
}

impl Content for Ran {
    const NAME: &'static str = "run";
    const VERSION: u32 = 1;
}

/// Why the run did not succeed.
struct Problem {
    code: FailureCode,
    reason: String,
    recovery: String,
}

/// The tests to run.
struct Request {
    /// Where the baseline is, or would be.
    baseline: PathBuf,
    /// `None` if the decision did not need to list the tests.
    suite: Option<TestSuite>,
    /// `None` for the full suite.
    tests: Option<BTreeSet<TestId>>,
}

/// Run the affected tests of the suite that `nextest` requests, with the baseline at `path` or at
/// its usual place. Without a safe selection, run the full suite.
// @mara implements REQ-RUN-PLAN
// @mara implements REQ-READ-ONLY
// @mara implements ADR-RUN-REPORT
pub fn run(nextest: &Nextest, path: Option<&Path>) -> Report<Ran> {
    let watch = match Watch::start() {
        Ok(watch) => watch,
        Err(error) => {
            let failure = Failure {
                code: FailureCode::Error,
                reason: format!("cannot prepare the run: {error}"),
                recovery: "Try again.".into(),
                previous_baseline: PreviousBaseline::Unverified,
            };
            return Report::failed(failure, None);
        }
    };
    let failed = |mut failure: Failure, content| {
        // A signal also makes the tools fail, and that is not the cause.
        if let (FailureCode::Error, Some(signal)) = (failure.code, watch.received()) {
            failure.reason = format!("{signal} stopped the run");
            failure.recovery = "Run again.".into();
        }
        Report::failed(failure, content)
    };

    let decided = decide(nextest, path, |mut decision| {
        let request = Request {
            baseline: decision.file.clone(),
            suite: decision.suite.take(),
            tests: match &decision.answer {
                Ok(Answer::Tests { tests, .. }) => Some(tests.keys().cloned().collect()),
                _ => None,
            },
        };
        (request, select::describe(decision))
    });
    let (request, (selected, unselected)) = match decided {
        Ok(decided) => decided,
        Err(error) => return failed(select::undecided(&error), None),
    };
    let mut previous_baseline = PreviousBaseline::Intact;
    if let Some(why) = unselected {
        if why.code != FailureCode::NoSafeSelection {
            let results = Results::default();
            return failed(why, Some(Ran { selected, results }));
        }
        previous_baseline = why.previous_baseline;
        // The tests have to run even if nobody can read this.
        let reason = why.reason;
        let _ = writeln!(
            io::stderr(),
            "cargo-ripple: running the full suite: {reason}"
        );
    }

    let executed = request.execute(nextest);
    let (results, problem) = executed.unwrap_or_else(|problem| (Results::default(), Some(problem)));
    let content = Ran { selected, results };
    let Some(problem) = problem else {
        return Report::success(content);
    };
    let failure = Failure {
        code: problem.code,
        reason: problem.reason,
        recovery: problem.recovery,
        previous_baseline,
    };
    failed(failure, Some(content))
}

impl Request {
    /// The error means that there is no plan.
    // @mara implements REQ-EXECUTED-SET
    fn execute(self, nextest: &Nextest) -> Result<(Results, Option<Problem>), Problem> {
        let workspace = Workspace::read(nextest)
            .map_err(|error| Problem::of_stop(&Stop::Unknown(FitError::Workspace(error))))?;
        let suite = match self.suite {
            Some(suite) => suite,
            None => list(nextest, &workspace.root, &self.baseline)
                .map_err(|error| Problem::of_stop(&Stop::Discovery(error)))?,
        };
        let plan = suite.plan(self.tests.as_ref().unwrap_or(suite.eligible()));
        if plan.tests().is_empty() {
            return Ok((Results::default(), None));
        }
        Ok(
            execute_plan(nextest, &plan, &workspace.root, &self.baseline).unwrap_or_else(
                |problem| {
                    let results = Results {
                        missing: plan.tests().iter().map(TestName::of).collect(),
                        ..Results::default()
                    };
                    (results, Some(problem))
                },
            ),
        )
    }
}

/// The error means that no planned test has a result.
// @mara implements REQ-EXECUTED-SET
fn execute_plan(
    nextest: &Nextest,
    plan: &TestPlan<'_>,
    workspace: &Path,
    baseline: &Path,
) -> Result<(Results, Option<Problem>), Problem> {
    let run_args = nextest
        .parts()
        .map_err(|error| Problem::of_stop(&Stop::Discovery(DiscoveryError::Unsupported(error))))?
        .run;

    let nothing = BTreeSet::new();
    Ok(match execute(plan, workspace, &run_args, baseline) {
        Ok((status, verdicts)) => judge(status, &verdicts, &nothing, &nothing),
        Err(CollectError::Mismatch(found)) => judge(
            found.status,
            &found.results,
            &found.missing,
            &found.unexpected,
        ),
        Err(error) => return Err(Problem::of_run(error)),
    })
}

/// A failed test comes first, since nextest cancels the remaining tests after one by default.
// @mara implements ADR-RUN-REPORT
fn judge(
    status: ExitStatus,
    verdicts: &BTreeMap<TestId, bool>,
    missing: &BTreeSet<TestId>,
    unexpected: &BTreeSet<TestId>,
) -> (Results, Option<Problem>) {
    let failed = verdicts.iter().filter(|(_, passed)| !**passed);
    let failed: Vec<_> = failed.map(|(test, _)| test).collect();
    let mut differences = Vec::new();
    if !missing.is_empty() {
        differences.push(format!("no result for {}", listed(missing)));
    }
    if !unexpected.is_empty() {
        differences.push(format!("not planned: {}", listed(unexpected)));
    }
    let differences = differences.join("; ");

    let problem = if !failed.is_empty() {
        let mut reason = format!("failed tests: {}", listed(&failed));
        if !differences.is_empty() {
            reason += &format!("; {differences}");
        }
        Some(Problem {
            code: FailureCode::TestsFailed,
            reason,
            recovery: "Make the tests pass, then run again.".into(),
        })
    } else if !differences.is_empty() {
        Some(Problem::error(
            format!("the nextest run ({status}) does not match its plan: {differences}"),
            "Correct what nextest printed, and change no code or test during the run. Then run \
             again.",
        ))
    } else if !status.success() {
        Some(Problem::error(
            format!("nextest failed ({status}), but it reported that every planned test passed"),
            "Correct what nextest printed, then run again.",
        ))
    } else {
        None
    };
    let results = Results {
        executed: verdicts.len(),
        failed: failed.into_iter().map(TestName::of).collect(),
        missing: missing.iter().map(TestName::of).collect(),
        unexpected: unexpected.iter().map(TestName::of).collect(),
    };
    (results, problem)
}

impl Problem {
    fn error(reason: String, recovery: &str) -> Self {
        Self {
            code: FailureCode::Error,
            reason,
            recovery: recovery.into(),
        }
    }

    fn of_stop(stop: &Stop) -> Self {
        let (reason, recovery) = select::explain_stop(stop);
        Self::error(reason, &recovery)
    }

    fn of_run(error: CollectError) -> Self {
        match error {
            CollectError::Io(error) => Self::error(
                format!("cannot run nextest: {error}"),
                "Correct the named tool or file, then run again.",
            ),
            CollectError::Store(error) => Self::of_stop(&Stop::Unreadable(error)),
            CollectError::ReportConflict { .. } => Self::error(
                error.to_string(),
                "Change `junit.path` or `store.dir` in the nextest configuration, or name \
                 another file with `--baseline`, then run again.",
            ),
            CollectError::UnusableReport { .. } => Self::error(
                error.to_string(),
                "Change `junit.path` in the nextest profile, or move away what is at this path, \
                 then run again.",
            ),
            error => Self::error(
                error.to_string(),
                "Correct what nextest printed, then run again.",
            ),
        }
    }
}

impl fmt::Display for Ran {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Results {
            executed,
            failed,
            missing,
            unexpected,
        } = &self.results;
        write!(f, "{}\nexecuted tests: {executed}", self.selected)?;
        for (label, tests) in [
            ("failed", failed),
            ("no result", missing),
            ("not planned", unexpected),
        ] {
            for TestName { binary, test, .. } in tests {
                write!(f, "\n  {label}: {binary} {test}")?;
            }
        }
        Ok(())
    }
}
