//! Collects the requested suite and publishes a baseline, or reports why it stored nothing.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Serialize, Serializer};

use crate::baseline::history::Checkout;
use crate::baseline::store::{BaselineFiles, DEFAULT_PATH, StoreError, load, publish_unless};
use crate::baseline::{Baseline, Context, ContextError, Refresh, TestCoverage, TestEvidence};
use crate::build::{BuildConfig, BuildOptions};
use crate::collection::{self, CollectError, Collection, RunMismatch};
use crate::config::{ConfigError, Workspace};
use crate::items::workspace::{Outputs, PathBase, SnapshotError, WorkspaceSnapshot, uncommitted};
use crate::nextest::{DiscoveryError, Nextest, TestId};
use crate::process::{self, Watch};
use crate::report::{Content, Failure, FailureCode, PreviousBaseline, Report, listed};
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
    NotStored(Cause),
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

/// What stopped the collection, with the details that a caller can act on.
#[derive(Debug)]
pub enum Cause {
    Interrupted,
    InvalidWorkspace,
    UnreadableCheckout,
    SetupFailed,
    UnknownInputs,
    BuildFailed,
    DiscoveryFailed,
    RunFailed,
    StorageFailed,
    DirtyCheckout {
        /// The files that differ from the commit.
        paths: Vec<String>,
    },
    /// Nextest would write its report over the baseline or a file that belongs to it.
    ConflictingReport,
    /// The requested suite has no eligible test.
    NoTests,
    ChangedInputs {
        /// The files that changed during the collection.
        paths: Vec<String>,
        /// The inputs of the context that changed, and `revision` if the commit did.
        inputs: Vec<String>,
    },
    MissingResults {
        /// The planned tests without a result.
        missing: Vec<TestName>,
        /// The tests that ran outside the plan.
        unexpected: Vec<TestName>,
        /// The tests that ran without coverage collection, or started without a result.
        unaccounted: Vec<TestName>,
    },
    NoUsableCoverage,
    ReplacedBaseline,
    UnreadableBaseline,
    TestsFailed {
        /// Nextest can also fail a run without naming a test.
        failed: Vec<TestName>,
    },
}

impl Cause {
    /// The stable code and the outcome that it belongs to.
    // @mara implements ADR-COLLECT-REPORT
    fn contract(&self) -> (&'static str, FailureCode) {
        use FailureCode::{Error, Refused, TestsFailed};
        match self {
            Self::Interrupted => ("interrupted", Error),
            Self::InvalidWorkspace => ("invalid-workspace", Error),
            Self::UnreadableCheckout => ("unreadable-checkout", Error),
            Self::SetupFailed => ("setup-failed", Error),
            Self::UnknownInputs => ("unknown-inputs", Error),
            Self::BuildFailed => ("build-failed", Error),
            Self::DiscoveryFailed => ("discovery-failed", Error),
            Self::RunFailed => ("run-failed", Error),
            Self::StorageFailed => ("storage-failed", Error),
            Self::DirtyCheckout { .. } => ("dirty-checkout", Refused),
            Self::ConflictingReport => ("conflicting-report", Refused),
            Self::NoTests => ("no-tests", Refused),
            Self::ChangedInputs { .. } => ("changed-inputs", Refused),
            Self::MissingResults { .. } => ("missing-results", Refused),
            Self::NoUsableCoverage => ("no-usable-coverage", Refused),
            Self::ReplacedBaseline => ("replaced-baseline", Refused),
            Self::UnreadableBaseline => ("unreadable-baseline", Refused),
            Self::TestsFailed { .. } => ("tests-failed", TestsFailed),
        }
    }
}

/// Every list is present, so a caller needs no case for each cause. One that does not apply is
/// empty.
impl Serialize for Cause {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Default, Serialize)]
        struct Fields<'a> {
            cause: &'static str,
            paths: &'a [String],
            inputs: &'a [String],
            failed: &'a [TestName],
            missing: &'a [TestName],
            unexpected: &'a [TestName],
            unaccounted: &'a [TestName],
        }
        let mut fields = Fields {
            cause: self.contract().0,
            ..Fields::default()
        };
        match self {
            Self::DirtyCheckout { paths } => fields.paths = paths,
            Self::ChangedInputs { paths, inputs } => {
                (fields.paths, fields.inputs) = (paths, inputs);
            }
            Self::MissingResults {
                missing,
                unexpected,
                unaccounted,
            } => {
                (fields.missing, fields.unexpected) = (missing, unexpected);
                fields.unaccounted = unaccounted;
            }
            Self::TestsFailed { failed } => fields.failed = failed,
            _ => {}
        }
        fields.serialize(serializer)
    }
}

impl Collected {
    /// The file that now holds a new baseline, if there is one.
    pub fn published(&self) -> Option<&str> {
        let stored = !matches!(self.result, CollectionResult::NotStored(_));
        stored.then_some(&*self.baseline)
    }
}

impl Content for Collected {
    const NAME: &'static str = "collect";
    const VERSION: u32 = 1;
}

/// How a report names the commit among the inputs that changed.
const REVISION: &str = "revision";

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
    NoTests,
    Run(CollectError),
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
    // The signals have their usual effect again once this goes out of scope.
    let watch = match Watch::start() {
        Ok(watch) => watch,
        Err(error) => return Stop::Setup(error).report(None, unverified),
    };
    // A signal also makes the tools fail, and that is not the cause.
    let failed = |stop, file, previous| {
        let stop = watch.received().map_or(stop, Stop::Interrupted);
        stop.report(file, previous)
    };
    let workspace = match Workspace::read(nextest) {
        Ok(workspace) => workspace,
        Err(error) => return failed(Stop::Workspace(error), None, unverified),
    };
    let file = match path {
        Some(path) => nextest.working_directory.join(path),
        None => workspace.root.join(DEFAULT_PATH),
    };
    // The run can take long, so find a file that nothing may replace before it starts.
    let previous = match load(&file) {
        Ok(previous) => previous,
        Err(error) => return failed(Stop::Store(error), Some(&file), unverified),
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
        Err(stop) => failed(stop, Some(&file), state),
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
    let own = BaselineFiles::of(file).map_err(Stop::Store)?;
    let mut outputs = Outputs::of(&workspace.output_directories);
    // What the previous baseline lists there is no output. The build may not name it, for example if
    // only a test reads it.
    // @mara implements ADR-COLLECTION-INPUTS
    if let Some(previous) = previous.filter(|previous| previous.path_base == base.workspace) {
        let inputs = previous.inputs.keys();
        outputs.keep(inputs.map(|path| base.root.join(path.as_path())));
    }
    // @mara implements ADR-COLLECTION-INPUTS
    let require_clean = |outputs: &Outputs, except: Option<&Path>| {
        if checkout.is_none() {
            return Ok(());
        }
        let mut paths = uncommitted(&base.root, outputs).map_err(Stop::Checkout)?;
        paths.retain(|path| Some(path.as_path()) != except && !own.contains(&base.root.join(path)));
        match paths.is_empty() {
            true => Ok(()),
            false => Err(Stop::Dirty(paths)),
        }
    };
    require_clean(&outputs, None)?;
    let revision = checkout.as_ref().and_then(|checkout| checkout.head.clone());
    // A commit leaves the checkout clean, so only the revision shows it.
    // @mara implements ADR-COLLECTION-INPUTS
    let has_moved = || {
        let now = Checkout::open(&base).map_err(Stop::Checkout)?;
        Ok(now.and_then(|checkout| checkout.head) != revision)
    };

    let parts = nextest.parts().map_err(Stop::Setup)?;
    let manifest_path = nextest.manifest_path().map_err(Stop::Setup)?;
    let report = collection::requested(nextest, &workspace.root);
    let report = report.map_err(|error| Stop::Context(error.into()))?;
    // The run checks this again, since the build can change it. This spares the user the wait.
    report.require_apart(file).map_err(Stop::of_run)?;
    let lockfile = base.workspace.join("Cargo.lock");
    let had_lockfile = base.root.join(&lockfile).exists();
    // Cargo resolves the dependencies here and writes a missing lockfile. Everything below
    // therefore sees the lockfile that the build uses, as does a later `status`.
    // @mara implements ADR-COLLECTION-INPUTS
    let config = BuildConfig::prepare(BuildOptions {
        directory: nextest.working_directory.clone(),
        environment: nextest.variables(),
        manifest_path: manifest_path.map(PathBuf::from),
        global_args: parts.global,
        ripple: std::env::current_exe().map_err(Stop::Setup)?,
    })
    .map_err(Stop::Setup)?;
    let capture = |known, outputs: &Outputs| {
        let root = &workspace.root;
        let snapshot = WorkspaceSnapshot::capture_with(root, known, Some(&own), outputs);
        snapshot.map_err(Stop::Checkout)
    };
    let current = || Context::current(nextest, workspace, &base.root).map_err(Stop::Context);
    let mut snapshot = capture(None, &outputs)?;
    // An edit since the first look would otherwise count as part of the commit.
    require_clean(&outputs, (!had_lockfile).then_some(&lockfile))?;
    if has_moved()? {
        return Err(Stop::Changed {
            paths: BTreeSet::new(),
            inputs: vec![REVISION.into()],
        });
    }
    let context = current()?;

    let output = config.build(&parts.build).map_err(Stop::Build)?;
    // Only the compiler knows which files of a target directory without a cache mark are sources.
    // @mara implements ADR-COLLECTION-INPUTS
    let compiled = output.sources.iter().chain(&output.sources_in_outputs);
    let late = outputs.keep(compiled.cloned());
    if !late.is_empty() {
        let mut found = capture(None, &outputs)?.inputs;
        found.retain(|path, _| {
            late.contains(&base.root.join(path.as_path())) && !snapshot.inputs.contains_key(path)
        });
        // The first snapshot holds every tracked file, so Git does not track these.
        if checkout.is_some() && !found.is_empty() {
            let paths = found.keys().map(|path| path.as_path().into());
            return Err(Stop::Dirty(paths.collect()));
        }
        snapshot.inputs.extend(found);
    }
    let suite = config.nextest(&parts.suite, &parts.filters).discover();
    let suite = suite.map_err(Stop::Discovery)?;
    let plan = suite.plan(suite.eligible());
    if plan.tests().is_empty() {
        return Err(Stop::NoTests);
    }
    let (root, run) = (&snapshot.root, &parts.run);
    let collection = collection::collect_for(&config, &output, root, &plan, run, Some(file));
    let collection = collection.map_err(Stop::of_run)?;
    require_passed(&collection)?;

    // The hits describe the files that the build and the tests read.
    // @mara implements ADR-COLLECTION-INPUTS
    let (after, now) = (capture(Some(&snapshot), &outputs)?, current()?);
    let differences = context.differences(&now);
    let paths = match snapshot.changes_to(&after) {
        Ok(changes) => changes.keys().map(|path| path.as_path().into()).collect(),
        // The manifest lies below another root now, such as that of a new repository.
        Err(_) => BTreeSet::from([base.workspace.join("Cargo.toml")]),
    };
    let inputs = differences.iter().map(|found| found.input.to_string());
    let mut inputs: Vec<_> = inputs.collect();
    inputs.extend(has_moved()?.then(|| REVISION.to_owned()));
    if !paths.is_empty() || !inputs.is_empty() {
        return Err(Stop::Changed { paths, inputs });
    }

    let (mut tests, mut losses) = (BTreeMap::new(), Vec::new());
    for (test, collected) in &collection.tests {
        let (coverage, lost) = TestCoverage::with_losses(&collected.attempts, &snapshot);
        losses.extend(lost.into_iter().map(|loss| Loss {
            test: TestName::of(test),
            attempt: loss.attempt,
            reason: loss.reason,
        }));
        let origin = revision.clone();
        tests.insert(test.clone(), TestEvidence { coverage, origin });
    }
    let mut coverage = tests.values().map(|evidence| &evidence.coverage);
    // @mara implements REQ-COLLECTION-RESULTS
    if coverage.all(|found| matches!(found, TestCoverage::Missing { .. })) {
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
    // This runs Git, which an interruption stops, so it comes before the publication.
    let stored = Box::new(Stored {
        tests: baseline.tests.len(),
        losses,
        evidence: Evidence::of(&baseline.header(), checkout.as_ref()),
    });
    let started_from = previous.map(Baseline::identity);
    publish_unless(file, &baseline, started_from, process::check).map_err(Stop::Store)?;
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
            CollectError::Store(error) => Self::Store(error),
            error => Self::Run(error),
        }
    }

    /// The cause, the reason, and what the caller can do next. Everything that a report says about
    /// a stop comes from here.
    // @mara implements ADR-COLLECT-REPORT
    fn explain(self) -> (Cause, String, String) {
        let texts = |paths: BTreeSet<PathBuf>| -> Vec<_> {
            let paths = paths.iter().map(|path| path.display().to_string());
            paths.collect()
        };
        let names = |tests: &BTreeSet<TestId>| tests.iter().map(TestName::of).collect::<Vec<_>>();
        let (cause, reason, recovery) = match self {
            Self::Interrupted(signal) => (
                Cause::Interrupted,
                format!("{signal} stopped the collection"),
                "Collect again",
            ),
            Self::Workspace(error) => (
                Cause::InvalidWorkspace,
                error.to_string(),
                "Correct the workspace or its manifest, then collect again",
            ),
            Self::Checkout(error) => (
                Cause::UnreadableCheckout,
                error.to_string(),
                "Make the checkout readable, then collect again",
            ),
            Self::Dirty(paths) => {
                let paths = texts(paths);
                let reason = format!("the checkout differs from its commit in {}", listed(&paths));
                let recovery = "Commit, ignore, or remove these files, then collect again";
                (Cause::DirtyCheckout { paths }, reason, recovery)
            }
            Self::Run(error @ CollectError::ReportConflict { .. }) => (
                Cause::ConflictingReport,
                error.to_string(),
                "Change `junit.path` in the nextest profile, or name another file with \
                 `--baseline`, then collect again",
            ),
            Self::Setup(error) => (
                Cause::SetupFailed,
                format!("cannot prepare the collection: {error}"),
                "Correct the named option, tool, or file, then collect again",
            ),
            Self::Context(error) => (
                Cause::UnknownInputs,
                format!("cannot find out the current inputs: {error}"),
                "Correct the named tool or file, then collect again",
            ),
            Self::Build(error) => (
                Cause::BuildFailed,
                error.to_string(),
                "Correct the errors that Cargo printed, then collect again",
            ),
            Self::Discovery(error) => (
                Cause::DiscoveryFailed,
                error.to_string(),
                "Correct the suite or its options, then collect again",
            ),
            Self::NoTests => (
                Cause::NoTests,
                "the requested suite has no test to run, so there is no coverage to store".into(),
                "Correct the filters and the options for nextest, then collect again",
            ),
            Self::Run(CollectError::Mismatch(mismatch)) => {
                let RunMismatch {
                    missing,
                    unexpected,
                    bypassed,
                    unreported,
                    ..
                } = &*mismatch;
                let attempts = bypassed.union(unreported);
                let unaccounted = attempts.map(|attempt| attempt.test.clone()).collect();
                (
                    Cause::MissingResults {
                        missing: names(missing),
                        unexpected: names(unexpected),
                        unaccounted: names(&unaccounted),
                    },
                    mismatch.to_string(),
                    "Make every planned test finish under the collection, then collect again",
                )
            }
            Self::Run(error) => (
                Cause::RunFailed,
                error.to_string(),
                "Correct the named setting or tool, then collect again",
            ),
            Self::TestsFailed(mut reason, failed) => {
                // A mismatch names them already.
                for test in &failed {
                    let line = format!("\n  failed: {test}");
                    if !reason.contains(&line) {
                        reason += &line;
                    }
                }
                let failed = names(&failed);
                let recovery = "Make the tests pass, then collect again";
                (Cause::TestsFailed { failed }, reason, recovery)
            }
            Self::Changed { paths, inputs } => {
                let paths = texts(paths);
                let reason = format!(
                    "these inputs changed during the collection: {}",
                    listed(paths.iter().chain(&inputs))
                );
                (
                    Cause::ChangedInputs { paths, inputs },
                    reason,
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
                    Cause::NoUsableCoverage,
                    reason,
                    "Let the tests keep LLVM_PROFILE_FILE and end normally, then collect again",
                )
            }
            Self::Store(error) => {
                let cause = match error {
                    StoreError::Stale { .. } => Cause::ReplacedBaseline,
                    StoreError::Cancelled(_) => Cause::Interrupted,
                    StoreError::Io { .. } | StoreError::Write { .. } => Cause::StorageFailed,
                    StoreError::NotABaseline(_)
                    | StoreError::Version { .. }
                    | StoreError::Damaged { .. }
                    | StoreError::Unsettled { .. } => Cause::UnreadableBaseline,
                };
                (cause, error.reason(), error.recovery())
            }
        };
        (cause, reason, format!("{recovery}."))
    }

    fn report(self, file: Option<&Path>, previous: PreviousBaseline) -> Report<Collected> {
        let previous_baseline = match &self {
            Self::Store(StoreError::Stale { current, .. }) => match current {
                Some(_) => PreviousBaseline::Intact,
                None => PreviousBaseline::Absent,
            },
            Self::Store(error)
                if !matches!(error, StoreError::Write { .. } | StoreError::Cancelled(_)) =>
            {
                PreviousBaseline::Unverified
            }
            _ => previous,
        };
        let (cause, reason, recovery) = self.explain();
        let (_, code) = cause.contract();
        let content = file.map(|file| Collected {
            baseline: file.display().to_string(),
            result: CollectionResult::NotStored(cause),
        });
        let failure = Failure {
            code,
            reason,
            recovery,
            previous_baseline,
        };
        Report::failed(failure, content)
    }
}

impl TestName {
    pub(crate) fn of(test: &TestId) -> Self {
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
            CollectionResult::NotStored(cause) => {
                return write!(f, "not stored ({})", cause.contract().0);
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
