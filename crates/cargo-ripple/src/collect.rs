//! Collects the requested suite and publishes a baseline, or reports why it stored nothing.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

use crate::baseline::history::Checkout;
use crate::baseline::store::{DEFAULT_PATH, StoreError, load, publish};
use crate::baseline::{Baseline, Context, ContextError, Refresh, TestCoverage, TestEvidence};
use crate::build::{BuildConfig, BuildOptions};
use crate::collection::{self, AttemptCoverage, CollectError, Collection, Coverage, RunMismatch};
use crate::config::{ConfigError, Workspace};
use crate::interrupt;
use crate::items::workspace::{PathBase, SnapshotError, WorkspaceSnapshot, uncommitted};
use crate::nextest::{DiscoveryError, Nextest, TestId};
use crate::report::{Content, Failure, FailureCode, PreviousBaseline, Report};
use crate::status::Evidence;

/// Only [`collect`] makes one and puts it into a report, so the outcome always fits the result.
// @mara implements REQ-REFRESH-OUTCOME
#[derive(Debug, Serialize)]
#[non_exhaustive]
pub struct Collected {
    /// The file that holds the baseline.
    pub baseline: String,
    #[serde(flatten)]
    pub result: CollectionResult,
}

// @mara implements ADR-COLLECT-REPORT
#[derive(Debug, Serialize)]
#[serde(tag = "result", rename_all = "kebab-case")]
pub enum CollectionResult {
    NewCoverage(Box<Stored>),
    /// Every test has the coverage that the previous baseline held.
    UnchangedCoverage(Box<Stored>),
    NotStored(Box<NotStored>),
}

/// The published baseline, as `status` reports it.
#[derive(Debug, Serialize)]
pub struct Stored {
    /// How many tests ran.
    pub tests: usize,
    /// Why coverage was lost. This can name local files, so the baseline does not hold it.
    pub losses: Vec<Loss>,
    #[serde(flatten)]
    pub evidence: Evidence,
}

#[derive(Debug, Serialize)]
pub struct Loss {
    #[serde(flatten)]
    pub test: TestName,
    /// Retries count from 1.
    pub attempt: usize,
    pub reason: String,
}

#[derive(Debug, Serialize)]
pub struct TestName {
    pub package: String,
    pub binary: String,
    pub test: String,
}

/// What stopped the collection. A list is empty if it does not apply to the cause.
#[derive(Debug, Serialize)]
pub struct NotStored {
    /// A stable code. Each belongs to one outcome.
    pub cause: &'static str,
    /// The files that differ from the commit, or that changed during the collection.
    pub paths: Vec<String>,
    /// The inputs of the context that changed during the collection.
    pub inputs: Vec<String>,
    pub failed: Vec<TestName>,
    /// The planned tests without a result.
    pub missing: Vec<TestName>,
    /// The tests that ran outside the plan.
    pub unexpected: Vec<TestName>,
    /// The tests that ran without coverage collection, or started without a result.
    pub unaccounted: Vec<TestName>,
}

impl Content for Collected {
    const NAME: &'static str = "collect";
    const VERSION: u32 = 1;
}

/// Why a collection stored nothing.
#[derive(Debug)]
enum Stop {
    Interrupted(&'static str),
    Workspace(ConfigError),
    Checkout(SnapshotError),
    Dirty(BTreeSet<PathBuf>),
    Setup(io::Error),
    Context(ContextError),
    Build(io::Error),
    Discovery(DiscoveryError),
    Run(CollectError),
    /// The tests that nextest names as failed. It can also fail the run without naming one.
    TestsFailed(String, BTreeSet<TestId>),
    Changed {
        paths: BTreeSet<PathBuf>,
        inputs: Vec<String>,
    },
    NoUsableCoverage(Vec<Loss>),
    Store(StoreError),
}

/// Run every eligible test of the suite that `nextest` requests, and replace the baseline at
/// `path` or at its usual place. Any failure leaves the previous baseline as it was.
// @mara implements REQ-FULL-COLLECTION
// @mara implements REQ-PUBLISH-BASELINE
pub fn collect(nextest: &Nextest, path: Option<&Path>) -> Report<Collected> {
    let unverified = PreviousBaseline::Unverified;
    if let Err(error) = interrupt::watch() {
        return Stop::Setup(error).report(None, unverified);
    }
    let workspace = match Workspace::read(nextest) {
        Ok(workspace) => workspace,
        Err(error) => return Stop::Workspace(error).report(None, unverified),
    };
    let file = match path {
        Some(path) => nextest.working_directory.join(path),
        None => workspace.root.join(DEFAULT_PATH),
    };
    // The run can take long, so find a file that nothing may replace before it starts.
    let previous = match load(&file) {
        Ok(previous) => previous,
        Err(error) => return Stop::Store(error).report(Some(&file), unverified),
    };
    let state = match &previous {
        Some(_) => PreviousBaseline::Intact,
        None => PreviousBaseline::Absent,
    };
    match replace(nextest, &workspace, &file, previous.as_ref()) {
        Ok(result) => Report::success(Collected {
            baseline: file.display().to_string(),
            result,
        }),
        Err(stop) => stop.report(Some(&file), state),
    }
}

fn replace(
    nextest: &Nextest,
    workspace: &Workspace,
    file: &Path,
    previous: Option<&Baseline>,
) -> Result<CollectionResult, Stop> {
    let base = PathBase::of(&workspace.root).map_err(Stop::Checkout)?;
    let checkout = Checkout::open(&base).map_err(Stop::Checkout)?;
    let require_clean = |except: Option<&Path>| {
        if checkout.is_none() {
            return Ok(());
        }
        let mut paths = uncommitted(&base.root).map_err(Stop::Checkout)?;
        paths.retain(|path| Some(path.as_path()) != except);
        match paths.is_empty() {
            true => Ok(()),
            false => Err(Stop::Dirty(paths)),
        }
    };
    require_clean(None)?;

    let parts = nextest.parts().map_err(Stop::Setup)?;
    let lockfile = base.workspace.join("Cargo.lock");
    let had_lockfile = base.root.join(&lockfile).exists();
    // Cargo resolves the dependencies here and writes a missing lockfile. Everything below
    // therefore sees the lockfile that the build uses, as does a later `status`.
    // @mara implements ADR-COLLECTION-INPUTS
    let config = BuildConfig::prepare(BuildOptions {
        directory: nextest.working_directory.clone(),
        environment: nextest.variables(),
        manifest_path: parts.manifest_path.map(PathBuf::from),
        global_args: parts.global,
        ripple: std::env::current_exe().map_err(Stop::Setup)?,
    })
    .map_err(Stop::Setup)?;
    let capture = |known| {
        let snapshot = WorkspaceSnapshot::capture(&workspace.root, known);
        snapshot.map_err(Stop::Checkout)
    };
    let current = || Context::current(nextest, workspace, &base.root).map_err(Stop::Context);
    let snapshot = capture(None)?;
    // An edit since the first look would otherwise count as part of the commit.
    require_clean((!had_lockfile).then_some(&lockfile))?;
    let context = current()?;

    let output = config.build(&parts.build).map_err(Stop::Build)?;
    let suite = config.nextest(&parts.suite, &parts.filters).discover();
    let suite = suite.map_err(Stop::Discovery)?;
    let plan = suite.plan(suite.eligible());
    let collection = collection::collect(&config, &output, &snapshot.root, &plan, &parts.run);
    let collection = collection.map_err(Stop::of_run)?;
    require_passed(&collection)?;

    // The hits describe the files that the build and the tests read.
    // @mara implements ADR-COLLECTION-INPUTS
    let (after, now) = (capture(Some(&snapshot))?, current()?);
    let differences = context.differences(&now);
    let paths = match snapshot.changes_to(&after) {
        Ok(changes) => changes.keys().map(|path| path.as_path().into()).collect(),
        // The manifest lies below another root now, such as that of a new repository.
        Err(_) => BTreeSet::from([base.workspace.join("Cargo.toml")]),
    };
    if !paths.is_empty() || !differences.is_empty() {
        let inputs = differences.iter().map(|found| found.input.to_string());
        return Err(Stop::Changed {
            paths,
            inputs: inputs.collect(),
        });
    }

    let losses = losses(&collection, &snapshot.root);
    let revision = checkout.as_ref().and_then(|checkout| checkout.head.clone());
    let evidence = |attempts: &[AttemptCoverage]| TestEvidence {
        coverage: TestCoverage::of(attempts, &snapshot),
        origin: revision.clone(),
    };
    let tests: BTreeMap<_, _> = collection
        .tests
        .iter()
        .map(|(test, collected)| (test.clone(), evidence(&collected.attempts)))
        .collect();
    let mut coverage = tests.values().map(|evidence| &evidence.coverage);
    // @mara implements REQ-COLLECTION-RESULTS
    if !tests.is_empty() && coverage.all(|found| matches!(found, TestCoverage::Missing { .. })) {
        return Err(Stop::NoUsableCoverage(losses));
    }
    let unchanged = covers_the_same(previous.map(|previous| &previous.tests), &tests);

    let elapsed = SystemTime::now().duration_since(UNIX_EPOCH);
    let baseline = Baseline {
        path_base: snapshot.workspace,
        context,
        refresh: Refresh {
            at: elapsed.map_or(0, |elapsed| elapsed.as_secs()),
            revision,
        },
        inputs: snapshot.inputs,
        tests,
    };
    // `Stop::report` sees the signal and names it.
    interrupt::check().map_err(Stop::Setup)?;
    publish(file, &baseline, previous.map(Baseline::identity)).map_err(Stop::Store)?;
    let stored = Box::new(Stored {
        tests: baseline.tests.len(),
        losses,
        evidence: Evidence::of(&baseline.header(), checkout.as_ref()),
    });
    Ok(match unchanged {
        true => CollectionResult::UnchangedCoverage(stored),
        false => CollectionResult::NewCoverage(stored),
    })
}

/// Nextest can fail a run in which each test passed at last, for example if a flaky test counts as
/// a failure.
fn require_passed(collection: &Collection) -> Result<(), Stop> {
    let tests = collection.tests.iter();
    let failed: BTreeSet<_> = tests
        .filter(|(_, result)| !result.passed)
        .map(|(test, _)| test.clone())
        .collect();
    match collection.status {
        Some(status) if !status.success() || !failed.is_empty() => Err(Stop::TestsFailed(
            format!("nextest failed ({status})"),
            failed,
        )),
        _ => Ok(()),
    }
}

/// Whether both hold the same tests with the same hits and gaps. The commits can differ.
fn covers_the_same(
    previous: Option<&BTreeMap<TestId, TestEvidence>>,
    tests: &BTreeMap<TestId, TestEvidence>,
) -> bool {
    let coverage = |(test, evidence): (_, &TestEvidence)| (test, evidence.coverage.clone());
    let previous = previous.into_iter().flatten().map(coverage);
    previous.eq(tests.iter().map(coverage))
}

/// Why each attempt lost hits.
fn losses(collection: &Collection, root: &Path) -> Vec<Loss> {
    let mut losses = Vec::new();
    for (test, collected) in &collection.tests {
        for (index, attempt) in collected.attempts.iter().enumerate() {
            let mut add = |reason: String| {
                losses.push(Loss {
                    test: TestName::of(test),
                    attempt: index + 1,
                    reason,
                });
            };
            let known = match attempt {
                AttemptCoverage::Recorded(known) => known,
                AttemptCoverage::Incomplete { known, reason } => {
                    add(reason.clone());
                    known
                }
                AttemptCoverage::Missing => {
                    add("the test left no profile".into());
                    continue;
                }
                AttemptCoverage::Unusable(reason) => {
                    add(reason.clone());
                    continue;
                }
            };
            let Coverage {
                unmapped,
                unresolved,
                ..
            } = known;
            if !unresolved.is_empty() {
                let files = listed(unresolved.iter().map(|path| path.display()));
                add(format!("no compiled file matches {files}"));
            }
            let outside = unmapped.iter().filter(|path| !path.starts_with(root));
            let outside: Vec<_> = outside.map(|path| path.display()).collect();
            if !outside.is_empty() {
                let files = listed(outside);
                add(format!(
                    "the hits in {files} lie outside {}",
                    root.display()
                ));
            }
        }
    }
    losses
}

/// A few names for people. The report holds all of them.
fn listed(names: impl IntoIterator<Item = impl fmt::Display>) -> String {
    const SHOWN: usize = 10;
    let names: Vec<_> = names.into_iter().map(|name| name.to_string()).collect();
    let mut text = names[..names.len().min(SHOWN)].join(", ");
    if names.len() > SHOWN {
        text += &format!(" and {} more", names.len() - SHOWN);
    }
    text
}

impl Stop {
    /// A failed test counts even if the results are incomplete. Nextest cancels the remaining tests
    /// after a failure by default.
    fn of_run(error: CollectError) -> Self {
        match error {
            CollectError::Mismatch(mismatch) if mismatch.results.values().any(|passed| !passed) => {
                let failed = mismatch.results.iter().filter(|(_, passed)| !**passed);
                let failed = failed.map(|(test, _)| test.clone()).collect();
                Self::TestsFailed(mismatch.to_string(), failed)
            }
            error => Self::Run(error),
        }
    }

    /// The outcome, the stable cause, the reason, and what the caller can do next. The report and
    /// the exit status both follow from this.
    // @mara implements ADR-COLLECT-REPORT
    fn describe(&self) -> (FailureCode, &'static str, String, String) {
        use FailureCode::{Error, Refused, TestsFailed};
        let (code, cause, reason, recovery) = match self {
            Self::Interrupted(signal) => (
                Error,
                "interrupted",
                format!("{signal} stopped the collection"),
                "Collect again",
            ),
            Self::Workspace(error) => (
                Error,
                "invalid-workspace",
                error.to_string(),
                "Correct the workspace or its manifest, then collect again",
            ),
            Self::Checkout(error) => (
                Error,
                "unreadable-checkout",
                error.to_string(),
                "Make the checkout readable, then collect again",
            ),
            Self::Dirty(paths) => (
                Refused,
                "dirty-checkout",
                format!(
                    "the checkout differs from its commit in {}",
                    listed(paths.iter().map(|path| path.display()))
                ),
                "Commit, ignore, or remove these files, then collect again",
            ),
            Self::Setup(error) => (
                Error,
                "setup-failed",
                format!("cannot prepare the collection: {error}"),
                "Correct the named option, tool, or file, then collect again",
            ),
            Self::Context(error) => (
                Error,
                "unknown-inputs",
                format!("cannot find out the current inputs: {error}"),
                "Correct the named tool or file, then collect again",
            ),
            Self::Build(error) => (
                Error,
                "build-failed",
                error.to_string(),
                "Correct the errors that Cargo printed, then collect again",
            ),
            Self::Discovery(error) => (
                Error,
                "discovery-failed",
                error.to_string(),
                "Correct the suite or its options, then collect again",
            ),
            Self::Run(error @ CollectError::Mismatch(_)) => (
                Refused,
                "missing-results",
                error.to_string(),
                "Make every planned test finish under the collection, then collect again",
            ),
            Self::Run(error) => (
                Error,
                "run-failed",
                error.to_string(),
                "Correct the named setting or tool, then collect again",
            ),
            Self::TestsFailed(reason, failed) => {
                let mut reason = reason.clone();
                // A mismatch names them already.
                for test in failed {
                    let line = format!("\n  failed: {test}");
                    if !reason.contains(&line) {
                        reason += &line;
                    }
                }
                let recovery = "Make the tests pass, then collect again";
                (TestsFailed, "tests-failed", reason, recovery)
            }
            Self::Changed { paths, inputs } => {
                let paths = paths.iter().map(|path| path.display().to_string());
                (
                    Refused,
                    "changed-inputs",
                    format!(
                        "these inputs changed during the collection: {}",
                        listed(paths.chain(inputs.iter().cloned()))
                    ),
                    "Collect again while nothing changes them. If a test writes one of these files, \
                     let it write elsewhere or ignore the file",
                )
            }
            Self::NoUsableCoverage(losses) => {
                let mut reason = "no test left usable coverage".to_owned();
                if let Some(Loss {
                    test, reason: why, ..
                }) = losses.first()
                {
                    reason += &format!(". For example, {} {}: {why}", test.binary, test.test);
                }
                (
                    Refused,
                    "no-usable-coverage",
                    reason,
                    "Let the tests keep LLVM_PROFILE_FILE and end normally, then collect again",
                )
            }
            Self::Store(error) => {
                let (code, cause) = match error {
                    StoreError::Stale { .. } => (Refused, "replaced-baseline"),
                    StoreError::Io { .. } | StoreError::Write { .. } => (Error, "storage-failed"),
                    StoreError::NotABaseline(_)
                    | StoreError::Version { .. }
                    | StoreError::Damaged { .. }
                    | StoreError::Unsettled { .. } => (Refused, "unreadable-baseline"),
                };
                (code, cause, error.reason(), error.recovery())
            }
        };
        (code, cause, reason, format!("{recovery}."))
    }

    fn report(self, file: Option<&Path>, previous: PreviousBaseline) -> Report<Collected> {
        // A signal also makes the tools fail, and that is not the cause.
        let stop = interrupt::received().map_or(self, Self::Interrupted);
        let previous_baseline = match &stop {
            Self::Store(StoreError::Stale { current, .. }) => match current {
                Some(_) => PreviousBaseline::Intact,
                None => PreviousBaseline::Absent,
            },
            Self::Store(error) if !matches!(error, StoreError::Write { .. }) => {
                PreviousBaseline::Unverified
            }
            _ => previous,
        };
        let (code, cause, reason, recovery) = stop.describe();
        let content = file.map(|file| Collected {
            baseline: file.display().to_string(),
            result: CollectionResult::NotStored(Box::new(stop.details(cause))),
        });
        let failure = Failure {
            code,
            reason,
            recovery,
            previous_baseline,
        };
        Report::failed(failure, content)
    }

    fn details(&self, cause: &'static str) -> NotStored {
        let mut details = NotStored {
            cause,
            paths: vec![],
            inputs: vec![],
            failed: vec![],
            missing: vec![],
            unexpected: vec![],
            unaccounted: vec![],
        };
        let texts = |paths: &BTreeSet<PathBuf>| {
            let paths = paths.iter().map(|path| path.display().to_string());
            paths.collect::<Vec<_>>()
        };
        let names = |tests: &BTreeSet<TestId>| tests.iter().map(TestName::of).collect::<Vec<_>>();
        match self {
            Self::Dirty(paths) => details.paths = texts(paths),
            Self::Changed { paths, inputs } => {
                details.paths = texts(paths);
                details.inputs.clone_from(inputs);
            }
            Self::TestsFailed(_, failed) => details.failed = names(failed),
            Self::Run(CollectError::Mismatch(mismatch)) => {
                let RunMismatch {
                    missing,
                    unexpected,
                    bypassed,
                    unreported,
                    ..
                } = &**mismatch;
                let attempts = bypassed.union(unreported);
                let unaccounted = attempts.map(|attempt| attempt.test.clone()).collect();
                details.missing = names(missing);
                details.unexpected = names(unexpected);
                details.unaccounted = names(&unaccounted);
            }
            _ => {}
        }
        details
    }
}

impl TestName {
    fn of(test: &TestId) -> Self {
        Self {
            package: test.binary.package.0.clone(),
            binary: test.binary.nextest_id.clone(),
            test: test.name.clone(),
        }
    }
}

impl fmt::Display for Collected {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "baseline: {}\nresult: ", self.baseline)?;
        let stored = match &self.result {
            // The failure on standard error says why.
            CollectionResult::NotStored(details) => {
                return write!(f, "not stored ({})", details.cause);
            }
            CollectionResult::NewCoverage(stored) => {
                f.write_str("new coverage")?;
                stored
            }
            CollectionResult::UnchangedCoverage(stored) => {
                f.write_str("unchanged coverage")?;
                stored
            }
        };
        write!(f, "\ntests: {}\n{}", stored.tests, stored.evidence)?;
        for Loss {
            test,
            attempt,
            reason,
        } in &stored.losses
        {
            let TestName { binary, test, .. } = test;
            write!(
                f,
                "\nlost coverage: {binary} {test}, attempt {attempt}: {reason}"
            )?;
        }
        Ok(())
    }
}
