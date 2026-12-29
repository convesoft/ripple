//! Collects the requested suite, or the part of it that a change affects, and publishes a baseline.
//! Otherwise it reports why it stored nothing.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Serialize, Serializer};

use crate::baseline::current::relative;
use crate::baseline::fit::{FitError, Place};
use crate::baseline::history::Checkout;
use crate::baseline::store::{BaselineFiles, DEFAULT_PATH, StoreError, load, publish_unless};
use crate::baseline::{
    Baseline, BuildScripts, Context, ContextError, Hits, Link, Refresh, TestCoverage, TestEvidence,
    link_target,
};
use crate::build::{BuildConfig, BuildOptions, is_rust};
use crate::collection::{self, CollectError, Collection, RunMismatch};
use crate::config::{ConfigError, RuleError, Workspace};
use crate::decision::{self, Answer, Compared, Judged};
use crate::items::SourcePath;
use crate::items::workspace::{Outputs, PathBase, SnapshotError, WorkspaceSnapshot, uncommitted};
use crate::nextest::{DiscoveryError, Nextest, Presence, Protected, TestId, TestSuite};
use crate::process::{self, Watch};
use crate::report::{Content, Failure, FailureCode, PreviousBaseline, Report, listed};
use crate::select::Silenced;
use crate::status::{Evidence, Reason, Reasons};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    /// Run every eligible test and replace the whole baseline.
    Full,
    /// Run the affected tests and keep the evidence of the others.
    Diff,
}

/// Only [`collect`] makes one and puts it into a report, so the outcome always fits the result.
// @mara implements REQ-REFRESH-OUTCOME
#[derive(Debug, Serialize)]
#[non_exhaustive]
pub struct Collected {
    /// The file that holds the baseline.
    pub baseline: String,
    #[serde(flatten)]
    pub findings: Findings,
    #[serde(flatten)]
    pub result: CollectionResult,
}

/// What a refresh found when it compared the workspace with the baseline. `paths` and `reasons` say
/// why it had to run the full eligible suite. At most one of them holds something.
// @mara implements ADR-COLLECT-REPORT
#[derive(Clone, Debug, Default, Serialize)]
pub struct Findings {
    /// The changed paths that can affect any test.
    #[serde(rename = "fallback_paths")]
    pub paths: Vec<String>,
    /// The changed files that rules silenced, as `select` reports them.
    pub silenced: Vec<Silenced>,
    /// Why the baseline does not fit, as `status` reports it.
    pub reasons: Vec<Reason>,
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
    /// How many tests the baseline holds.
    pub tests: usize,
    /// How many tests ran now.
    pub ran: usize,
    /// How many tests kept their earlier evidence.
    pub retained: usize,
    /// The stored tests that no longer exist.
    pub removed: Vec<TestName>,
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
    /// There is nothing to refresh.
    MissingBaseline,
    HiddenTests {
        /// The stored tests that need a refresh but that the request excludes or does not build.
        hidden: Vec<TestName>,
    },
    TestsFailed {
        /// Nextest can also fail a run without naming a test.
        failed: Vec<TestName>,
    },
}

impl Cause {
    /// The stable code and the outcome that it belongs to.
    // @mara implements ADR-COLLECT-REPORT
    pub(crate) fn contract(&self) -> (&'static str, FailureCode) {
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
            Self::MissingBaseline => ("missing-baseline", Refused),
            Self::HiddenTests { .. } => ("hidden-tests", Refused),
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
            hidden: &'a [TestName],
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
            Self::HiddenTests { hidden } => fields.hidden = hidden,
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
    /// A refresh cannot start from this baseline.
    Unreadable(StoreError),
    NoBaseline(PathBuf),
    Rule(RuleError),
    Hidden(BTreeSet<TestId>),
    /// Build scripts name these variables, and their values are not UTF-8. The private build
    /// directory holds what the scripts made from them.
    NotUtf8(BTreeSet<String>, PathBuf),
}

impl From<decision::Stop> for Stop {
    fn from(stop: decision::Stop) -> Self {
        match stop {
            decision::Stop::Unreadable(error) => Self::Store(error),
            decision::Stop::Unknown(FitError::Workspace(error)) => Self::Workspace(error),
            decision::Stop::Unknown(FitError::Checkout(error)) => Self::Checkout(error),
            decision::Stop::Unknown(FitError::Context(error)) => Self::Context(error),
            decision::Stop::Moved(moved) => Self::Changed {
                paths: BTreeSet::from([moved.after.join("Cargo.toml")]),
                inputs: Vec::new(),
            },
            decision::Stop::Discovery(error)
            | decision::Stop::Rule(RuleError {
                source: error @ DiscoveryError::Conflict(_),
                ..
            }) => Self::of_listing(error),
            decision::Stop::Rule(error) => Self::Rule(error),
        }
    }
}

/// What a collection does with every eligible test and every stored one. Each is in one set.
// @mara implements ADR-REFRESH-POINT
#[derive(Default)]
struct Plan<'a> {
    rerun: BTreeSet<&'a TestId>,
    /// These keep their evidence and its origin.
    retained: BTreeSet<&'a TestId>,
    /// These no longer exist.
    removed: BTreeSet<&'a TestId>,
    /// These need to run, but the request excludes them or does not build them. One is enough to
    /// refuse the collection.
    hidden: BTreeSet<&'a TestId>,
}

impl<'a> Plan<'a> {
    /// `affected` is `None` if every test needs to run. `same_build` tells whether the request builds
    /// what the baseline describes. Without that, a test that the build lacks can still exist.
    // @mara implements REQ-DIFF-COLLECTION
    // @mara implements ADR-TWO-INVENTORIES
    fn new(
        suite: &'a TestSuite,
        stored: &'a BTreeMap<TestId, TestEvidence>,
        affected: Option<&BTreeSet<TestId>>,
        same_build: bool,
    ) -> Self {
        let mut plan = Self::default();
        let eligible = suite.eligible();
        let others = stored.keys().filter(|test| !eligible.contains(*test));
        for test in eligible.iter().chain(others) {
            let affected = affected.is_none_or(|affected| affected.contains(test));
            let tests = match suite.presence(test) {
                Presence::Absent if same_build => &mut plan.removed,
                Presence::Eligible if affected => &mut plan.rerun,
                Presence::Excluded | Presence::Absent if affected => &mut plan.hidden,
                _ => &mut plan.retained,
            };
            tests.insert(test);
        }
        plan
    }
}

/// Collect the suite that `nextest` requests, and replace the baseline at `path` or at its usual
/// place. Any failure leaves the previous baseline as it was.
// @mara implements REQ-FULL-COLLECTION
// @mara implements REQ-DIFF-COLLECTION
// @mara implements REQ-PUBLISH-BASELINE
pub fn collect(nextest: &Nextest, path: Option<&Path>, mode: Mode) -> Report<Collected> {
    let unverified = PreviousBaseline::Unverified;
    // The signals have their usual effect again once this goes out of scope.
    let watch = match Watch::start() {
        Ok(watch) => watch,
        Err(error) => return Stop::Setup(error).report(None, unverified, Findings::default()),
    };
    // A signal also makes the tools fail, and that is not the cause.
    let failed = |stop, file, previous, findings| {
        let stop = watch.received().map_or(stop, Stop::Interrupted);
        stop.report(file, previous, findings)
    };
    let mut findings = Findings::default();
    let workspace = match Workspace::read(nextest) {
        Ok(workspace) => workspace,
        Err(error) => return failed(Stop::Workspace(error), None, unverified, findings),
    };
    let file = match path {
        Some(path) => nextest.working_directory.join(path),
        None => workspace.root.join(DEFAULT_PATH),
    };
    // The run can take long, so find a file that nothing may replace before it starts.
    let previous = match load(&file) {
        Ok(previous) => previous,
        Err(error) => {
            let stop = match mode {
                Mode::Full => Stop::Store(error),
                Mode::Diff => Stop::Unreadable(error),
            };
            return failed(stop, Some(&file), unverified, findings);
        }
    };
    let state = match &previous {
        Some(_) => PreviousBaseline::Intact,
        None => PreviousBaseline::Absent,
    };
    if mode == Mode::Diff && previous.is_none() {
        let stop = Stop::NoBaseline(file.clone());
        return failed(stop, Some(&file), state, findings);
    }
    let previous = previous.as_ref();
    match replace(nextest, &workspace, &file, previous, mode, &mut findings) {
        Ok(result) => Report::success(Collected {
            baseline: file.display().to_string(),
            findings,
            result,
        }),
        Err(stop) => failed(stop, Some(&file), state, findings),
    }
}

/// `findings` receives what a refresh found, even if the collection fails later.
fn replace(
    nextest: &Nextest,
    workspace: &Workspace,
    file: &Path,
    previous: Option<&Baseline>,
    mode: Mode,
    findings: &mut Findings,
) -> Result<CollectionResult, Stop> {
    // What this collection builds on. A full one compares its result with the previous baseline,
    // but takes nothing from it.
    let basis = previous.filter(|_| mode == Mode::Diff);
    let base = PathBase::of(&workspace.root).map_err(Stop::Checkout)?;
    let checkout = Checkout::open(&base).map_err(Stop::Checkout)?;
    let own = BaselineFiles::of(file).map_err(Stop::Store)?;
    let mut outputs = Outputs::of(&workspace.output_directories);
    // What the previous baseline lists there is no output.
    // @mara implements ADR-COLLECTION-INPUTS
    if let Some(previous) = previous.filter(|previous| previous.path_base == base.workspace) {
        let inputs = previous.inputs.keys();
        outputs.keep(inputs.map(|path| base.root.join(path.as_path())));
    }
    // @mara implements ADR-COLLECTION-INPUTS
    let require_clean = |except: Option<&Path>| {
        if checkout.is_none() {
            return Ok(());
        }
        let mut paths = uncommitted(&base.root, &outputs).map_err(Stop::Checkout)?;
        paths.retain(|path| Some(path.as_path()) != except && !own.contains(&base.root.join(path)));
        match paths.is_empty() {
            true => Ok(()),
            false => Err(Stop::Dirty(paths)),
        }
    };
    require_clean(None)?;
    let revision = checkout.as_ref().and_then(|checkout| checkout.head.clone());
    // A commit leaves the checkout clean, so only the revision shows it.
    // @mara implements ADR-COLLECTION-INPUTS
    let has_moved = || {
        let now = Checkout::open(&base).map_err(Stop::Checkout)?;
        Ok::<_, Stop>(now.and_then(|checkout| checkout.head) != revision)
    };

    let parts = nextest.parts().map_err(Stop::Setup)?;
    let manifest_path = nextest.manifest_path().map_err(Stop::Setup)?;
    let report = collection::requested(nextest, &workspace.root);
    let report = report.map_err(|error| Stop::Context(error.into()))?;
    // The run checks this again, since the build can change it. This spares the user the wait.
    report.require_apart(file).map_err(Stop::of_run)?;
    report.require_regular().map_err(Stop::of_run)?;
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
    if let Some(taken) = config.taken_by(file).map_err(Stop::Store)? {
        let error = format!(
            "the baseline {} needs the place of {}, which belongs to Ripple. Name another file \
             with `--baseline`",
            file.display(),
            taken.display()
        );
        return Err(Stop::Setup(io::Error::other(error)));
    }
    let capture = |known| {
        let root = &workspace.root;
        let snapshot = WorkspaceSnapshot::capture_with(root, known, Some(&own), &outputs);
        snapshot.map_err(Stop::Checkout)
    };
    let current = |script_variables: &BTreeSet<String>| {
        let context = Context::current(nextest, workspace, &base.root, script_variables);
        context.map_err(Stop::Context)
    };
    // Call this once the inputs are read. An edit since the first look would otherwise count as
    // part of the commit.
    let require_unmoved = || {
        require_clean((!had_lockfile).then_some(&lockfile))?;
        match has_moved()? {
            true => Err(Stop::Changed {
                paths: BTreeSet::new(),
                inputs: vec![REVISION.into()],
            }),
            false => Ok(()),
        }
    };
    // The build directory shows most of these itself, but not a link in a directory that was moved.
    let relinked = previous.filter(|previous| previous.path_base == base.workspace);
    let relinked = relinked.into_iter().flat_map(|previous| {
        let links = previous.relinked(&base.root);
        links.filter_map(|link| previous.compiled.get(link))
    });
    let relinked = relinked.flatten();
    let relinked = relinked.filter_map(|package| base.root.join(package).canonicalize().ok());
    let relinked = relinked.collect();
    let mut built = None;
    let mut list = |snapshot: &WorkspaceSnapshot| {
        let is_input = |path: &Path| snapshot.holds(path);
        let reserved = config.reserve().map_err(Stop::Setup)?;
        config.discard_relinked(&relinked).map_err(Stop::Setup)?;
        let output = config.build_with(&parts.build, &is_input);
        let output = output.map_err(Stop::Build)?;
        // Cargo does not notice when such a value changes, so a baseline could not describe it.
        // @mara implements ADR-CONTEXT-INPUTS
        let mut unclear = output.script_variables.clone();
        unclear.retain(|name| {
            let value = nextest.variable(name);
            value.is_some_and(|value| value.to_str().is_none())
        });
        if !unclear.is_empty() {
            return Err(Stop::NotUtf8(unclear, config.directory().into()));
        }
        let declared = workspace.configuration.linked_paths(&base.root);
        let requested = nextest.option_values("--target-dir").pop();
        let requested = requested.map(|path| nextest.working_directory.join(path));
        reserved.link(declared, requested).map_err(Stop::Setup)?;
        built = Some((output, reserved));
        let suite = config.nextest(&parts.suite, &parts.filters);
        let suite = suite.discover_beside(Some(Protected {
            baseline: file.into(),
            workspace: workspace.root.clone(),
        }));
        suite.map_err(Stop::of_listing)
    };

    let compare = |basis| {
        let place = Place::known(file.into(), workspace.clone());
        Compared::of(nextest, place, basis)
    };
    // `None` stands for every test.
    let mut affected = None;
    let mut suite = None;
    // The context holds the package, target, and feature options, and the manifests and the lockfile
    // that give them their meaning. Only an equal one proves that this request builds the same.
    let mut same_build = false;
    let (snapshot, mut context) = match basis.map(|basis| (basis, compare(basis))) {
        Some((basis, compared)) => match compared? {
            Ok(compared) => {
                same_build = true;
                require_unmoved()?;
                let list = || list(compared.current());
                let (changes, answer) = compared.select(basis, Judged::Stored, &mut suite, list);
                let effects = changes.iter().map(|(path, effect)| (*path, effect));
                findings.silenced = Silenced::among(effects);
                // A failure can still follow, and its report names these paths too.
                let unbounded = changes.iter().filter(|(_, change)| change.is_unbounded());
                findings.paths = unbounded.map(|(path, _)| text(path)).collect();
                if let Answer::Tests { tests, .. } = answer? {
                    affected = Some(tests.into_keys().collect::<BTreeSet<_>>());
                }
                compared.into_current()
            }
            Err(unfit) => {
                findings.reasons = Reasons::of(&unfit.differences).as_slice().to_vec();
                let snapshot = capture(None)?;
                require_unmoved()?;
                (snapshot, unfit.context)
            }
        },
        None => {
            let snapshot = capture(None)?;
            require_unmoved()?;
            (snapshot, current(&BTreeSet::new())?)
        }
    };
    let suite = match suite {
        Some(suite) => suite,
        None => list(&snapshot)?,
    };
    // Another collection can change the build directory once `_reserved` goes out of scope.
    let (mut output, _reserved) = built.expect("a listing builds the suite first");
    // Only the build shows which files its scripts read. The run can change one that Git ignores.
    // The next comparison then finds the change.
    let scripts = BuildScripts::of(&output.scripts, &snapshot, &own, &outputs);
    // An edit to a source that Git ignores goes unnoticed, as does one to a link that leads there.
    // @mara implements ADR-BASELINE-VALUE
    let below = |path: &Path| SourcePath::new(path.strip_prefix(&snapshot.root).ok()?);
    let mut sources = output.sources.iter();
    output.traceable &= sources.all(|source| snapshot.holds(source));
    // A link above the root leads to the whole checkout.
    let mut links = output.compiled_by.keys().filter_map(|path| below(path));
    output.traceable &= links.all(|path| snapshot.inputs.contains_key(&path));
    // @mara implements ADR-CHANGE-EFFECTS
    let compiled = output.compiled_by.iter().filter_map(|(source, packages)| {
        let path = below(source)?;
        let packages = packages.iter().map(|dir| relative(&snapshot.root, dir));
        let is_input = snapshot.inputs.contains_key(&path);
        is_input.then(|| (path, packages.collect()))
    });
    let compiled: BTreeMap<_, _> = compiled.collect();
    let targets = compiled.keys().filter_map(|path| {
        let target = link_target(&snapshot.root, path)?;
        Some((path.clone(), target))
    });
    let targets: BTreeMap<_, _> = targets.collect();

    let nothing = BTreeMap::new();
    let stored = basis.map_or(&nothing, |basis| &basis.tests);
    let verdicts = Plan::new(&suite, stored, affected.as_ref(), same_build);
    if !verdicts.hidden.is_empty() {
        let hidden = verdicts.hidden.into_iter().cloned();
        return Err(Stop::Hidden(hidden.collect()));
    }
    let plan = suite.plan(verdicts.rerun.iter().copied());
    if basis.is_none() && plan.tests().is_empty() {
        return Err(Stop::NoTests);
    }
    let (root, run) = (&snapshot.root, &parts.run);
    let collection = collection::collect_for(&config, &output, root, &plan, run, Some(file));
    let collection = collection.map_err(Stop::of_run)?;
    require_passed(&collection)?;

    // The hits describe the files that the build and the tests read.
    // @mara implements ADR-COLLECTION-INPUTS
    let (after, now) = (
        capture(Some(&snapshot))?,
        current(&output.script_variables)?,
    );
    context.take_script_variables(&now);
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

    let kept = stored.iter();
    let kept = kept.filter(|(test, _)| verdicts.retained.contains(test));
    let mut tests: BTreeMap<_, _> = kept
        .map(|(test, evidence)| (test.clone(), evidence.clone()))
        .collect();
    let mut losses = Vec::new();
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
    let hits = tests
        .values()
        .filter_map(|evidence| evidence.coverage.known());
    let hit: BTreeSet<_> = hits.flat_map(Hits::sources).collect();
    let is_rust =
        |file: &PathBuf| is_rust(file) || below(file).is_some_and(|path| hit.contains(&path));
    let links = targets.into_iter().map(|(path, target)| {
        let files = output.behind.get(&snapshot.root.join(path.as_path()));
        let leads_to_rust = files.into_iter().flatten().any(is_rust);
        let link = Link {
            target,
            leads_to_rust,
        };
        (path, link)
    });
    let links = links.collect();
    let unchanged = covers_the_same(previous.map(|previous| &previous.tests), &tests);
    let mut coverage = tests.values().map(|evidence| &evidence.coverage);
    // @mara implements REQ-COLLECTION-RESULTS
    let unusable = coverage.all(|found| matches!(found, TestCoverage::Missing { .. }));
    if unusable && !tests.is_empty() && !unchanged {
        return Err(Stop::NoUsableCoverage(losses));
    }

    let elapsed = SystemTime::now().duration_since(UNIX_EPOCH);
    let baseline = Baseline {
        path_base: snapshot.workspace,
        context,
        refresh: Refresh {
            at: elapsed.map_or(0, |elapsed| elapsed.as_secs()),
            revision,
        },
        inputs: snapshot.inputs,
        scripts,
        compiled,
        links,
        tests,
    };
    // This runs Git, which an interruption stops, so it comes before the publication.
    let stored = Box::new(Stored {
        tests: baseline.tests.len(),
        ran: plan.tests().len(),
        retained: verdicts.retained.len(),
        removed: names(verdicts.removed),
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

fn text(path: &SourcePath) -> String {
    path.as_path().display().to_string()
}

fn names<'a>(tests: impl IntoIterator<Item = &'a TestId>) -> Vec<TestName> {
    tests.into_iter().map(TestName::of).collect()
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

    fn of_listing(error: DiscoveryError) -> Self {
        match error {
            DiscoveryError::Conflict(error) => Self::of_run(*error),
            error => Self::Discovery(error),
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
                "Change `junit.path` or `store.dir` in the nextest configuration, or name \
                 another file with `--baseline`, then collect again",
            ),
            Self::Run(error @ CollectError::UnusableReport { .. }) => (
                Cause::ConflictingReport,
                error.to_string(),
                "Change `junit.path` in the nextest profile, or move away what is at this path, \
                 then collect again",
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
            Self::NotUtf8(names, directory) => {
                let reason = format!(
                    "build scripts name variables whose values are not UTF-8, and Cargo does not \
                     notice when such a value changes: {}",
                    listed(names.iter().map(|name| format!("`{name}`")))
                );
                let recovery = format!(
                    "Unset each of them or give it a value in UTF-8. Delete the private build \
                     directory {}, because Cargo could reuse what the scripts made from the old \
                     values. Then collect again",
                    directory.display()
                );
                return (Cause::UnknownInputs, reason, recovery);
            }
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
                let unaccounted: BTreeSet<_> = attempts.map(|attempt| &attempt.test).collect();
                (
                    Cause::MissingResults {
                        missing: names(missing),
                        unexpected: names(unexpected),
                        unaccounted: names(unaccounted),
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
            Self::Unreadable(error) => return Self::unreadable(&error),
            Self::Store(error) => {
                let (reason, recovery) = (error.reason(), error.recovery());
                let cause = match error {
                    StoreError::Stale { .. } => Cause::ReplacedBaseline,
                    StoreError::Cancelled(_) => Cause::Interrupted,
                    StoreError::Io { .. } | StoreError::Write { .. } => Cause::StorageFailed,
                    StoreError::NotABaseline(_)
                    | StoreError::Version { .. }
                    | StoreError::Damaged { .. }
                    | StoreError::Unsettled { .. } => return Self::unreadable(&error),
                };
                (cause, reason, recovery)
            }
            Self::NoBaseline(file) => (
                Cause::MissingBaseline,
                format!("there is no baseline at {} to refresh", file.display()),
                "Collect one with `cargo ripple collect --full`",
            ),
            Self::Rule(error) => (
                Cause::DiscoveryFailed,
                error.to_string(),
                "Correct the filterset of the rule, then collect again",
            ),
            Self::Hidden(tests) => (
                Cause::HiddenTests {
                    hidden: names(&tests),
                },
                format!(
                    "the request excludes or does not build stored tests that need a refresh: {}",
                    listed(&tests)
                ),
                "Refresh again without a filter that excludes them, and with the options of the \
                 baseline for the profile, packages, targets, and features. If that does not help, \
                 or to store only the requested tests, use `cargo ripple collect --full`",
            ),
        };
        (cause, reason, format!("{recovery}."))
    }

    fn unreadable(error: &StoreError) -> (Cause, String, String) {
        let recovery = format!(
            "{}. Without a baseline, start with `cargo ripple collect --full`.",
            error.recovery()
        );
        (Cause::UnreadableBaseline, error.reason(), recovery)
    }

    fn report(
        self,
        file: Option<&Path>,
        previous: PreviousBaseline,
        findings: Findings,
    ) -> Report<Collected> {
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
            findings,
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
        writeln!(f, "baseline: {}", self.baseline)?;
        for path in &self.findings.paths {
            writeln!(f, "full suite needed: {path} can affect any test")?;
        }
        for silenced in &self.findings.silenced {
            writeln!(f, "{silenced}")?;
        }
        for reason in &self.findings.reasons {
            writeln!(f, "full suite needed: {}", reason.explanation)?;
        }
        f.write_str("result: ")?;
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
        let Stored {
            tests,
            ran,
            retained,
            removed,
            losses,
            evidence,
        } = &**stored;
        write!(f, "\ntests: {tests} ({ran} ran, {retained} retained)")?;
        for TestName { binary, test, .. } in removed {
            write!(f, "\nremoved: {binary} {test}")?;
        }
        write!(f, "\n{evidence}")?;
        for Loss {
            test,
            attempt,
            reason,
        } in losses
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
