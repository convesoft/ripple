//! Runs a planned suite once and keeps the coverage of each nextest attempt in memory.
//!
//! [`collect`] returns coverage only if nextest's own report accounts for exactly the planned
//! tests and the collection runner saw every attempt.

mod coverage;
mod report;
#[doc(hidden)]
pub mod runner;

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fmt;
use std::fs::{File, Permissions};
use std::io;
use std::os::fd::AsRawFd as _;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};

pub use coverage::{AttemptCoverage, Coverage};
pub use report::RunMismatch;
pub(crate) use report::requested;

use tempfile::TempDir;

use crate::baseline::store::StoreError;
use crate::build::{ArtifactId, BuildConfig, BuildOutput};
use crate::nextest::{TestBinaryId, TestId, TestPlan};
use crate::process;

/// The results of a run that matched its plan. Tests can still have failed.
#[derive(Clone, Debug)]
pub struct Collection {
    /// How nextest exited. `None` for an empty plan, which starts nothing.
    pub status: Option<ExitStatus>,
    /// Exactly the planned tests.
    pub tests: BTreeMap<TestId, CollectedTest>,
}

#[derive(Clone, Debug)]
pub struct CollectedTest {
    /// Nextest's verdict after all retries.
    pub passed: bool,
    /// One entry per attempt, in order. Never empty.
    pub attempts: Vec<AttemptCoverage>,
}

/// One process that nextest started for a test. Retries count from 1.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct AttemptId {
    pub test: TestId,
    pub number: u32,
}

/// Run the plan and map the coverage of every attempt to Rust items.
///
/// Get the plan from [`BuildConfig::nextest`] and `output` from [`BuildConfig::build`] with the
/// matching options. `root` is the directory that item paths are relative to, as in
/// [`WorkspaceSnapshot::root`](crate::items::workspace::WorkspaceSnapshot::root). `run_args` are
/// options of `cargo nextest run` that do not filter tests, such as `--retries`. Pass
/// configuration, profiles and `--config` to [`BuildConfig::nextest`] instead.
// @mara implements ADR-NEXTEST
// @mara implements ADR-RUN-EVIDENCE
// @mara implements REQ-COLLECTION-RESULTS
pub fn collect(
    config: &BuildConfig,
    output: &BuildOutput,
    root: &Path,
    plan: &TestPlan<'_>,
    run_args: &[OsString],
) -> Result<Collection, CollectError> {
    collect_for(config, output, root, plan, run_args, None)
}

/// The same, unless the report of nextest would damage `baseline`.
pub(crate) fn collect_for(
    config: &BuildConfig,
    output: &BuildOutput,
    root: &Path,
    plan: &TestPlan<'_>,
    run_args: &[OsString],
    baseline: Option<&Path>,
) -> Result<Collection, CollectError> {
    if plan.tests().is_empty() {
        return Ok(Collection {
            status: None,
            tests: BTreeMap::new(),
        });
    }
    let foreign = foreign_binaries(output, plan);
    if !foreign.is_empty() {
        return Err(CollectError::OtherBuild(foreign));
    }
    if let Some(setting) = runner::configured(plan.suite())? {
        return Err(CollectError::RunnerConflict(setting));
    }
    let mapper = coverage::Mapper::new(plan.suite().platforms(), output, root)?;
    let session = runner::Session::create(config, plan.suite().platforms())?;
    let nextest_config = plan.nextest_config(config.workspace_root())?;
    let destination = report::Destination::choose(
        &nextest_config,
        config.workspace_root(),
        session.directory(),
        baseline,
    )?;

    let mut command = plan.run_command(&nextest_config, session.directory())?;
    command
        .args(session.nextest_args())
        // An outer nextest run sets this. The runner would take a listing for a test.
        .env_remove(runner::TEST_NAME);
    let status = start(command, &destination, run_args)?;
    let attempts = session.attempts(plan.suite())?;
    let results = destination.read(status, plan.suite(), &attempts.run_ids)?;
    let recorded = attempts.profiles.keys().cloned().collect();
    let verdicts = report::compare(status, plan.tests(), results, Some(&recorded))
        .map_err(CollectError::Mismatch)?;

    let coverage = mapper.map(plan.suite(), &session, &attempts.profiles)?;
    let mut tests: BTreeMap<_, _> = verdicts
        .into_iter()
        .map(|(test, passed)| {
            let collected = CollectedTest {
                passed,
                attempts: Vec::new(),
            };
            (test, collected)
        })
        .collect();
    // Attempts of one test are sorted by number.
    for (attempt, coverage) in coverage {
        if let Some(test) = tests.get_mut(&attempt.test) {
            test.attempts.push(coverage);
        }
    }
    Ok(Collection {
        status: Some(status),
        tests,
    })
}

/// Run the plan as the user would, without the collection runner. Returns nextest's verdict on
/// exactly the planned tests, where `true` means passed. `workspace` is the root of the Cargo
/// workspace. This fails if the report of nextest would damage `baseline`.
///
/// Nextest starts even for an empty plan, and then fails.
// @mara implements ADR-EXACT-EXECUTION
pub(crate) fn execute(
    plan: &TestPlan<'_>,
    workspace: &Path,
    run_args: &[OsString],
    baseline: &Path,
) -> Result<(ExitStatus, BTreeMap<TestId, bool>), CollectError> {
    let scratch = private_directory("run-", &std::env::temp_dir())?;
    let config = plan.nextest_config(workspace)?;
    let destination =
        report::Destination::choose(&config, workspace, scratch.path(), Some(baseline))?;
    let command = plan.run_command(&config, scratch.path())?;
    let status = start(command, &destination, run_args)?;
    let results = destination.read(status, plan.suite(), &BTreeSet::new())?;
    let verdicts = report::compare(status, plan.tests(), results, None);
    Ok((status, verdicts.map_err(CollectError::Mismatch)?))
}

/// Run nextest and let it write its report to `destination`.
fn start(
    mut command: Command,
    destination: &report::Destination,
    run_args: &[OsString],
) -> io::Result<ExitStatus> {
    command
        .args(destination.nextest_args())
        .args(run_args)
        // Standard output is for the result of Ripple.
        .stdout(io::stderr());
    Ok(process::run(&mut command, process::NEXTEST_GRACE)?.status)
}

/// A temporary directory that only the user can enter.
fn private_directory(prefix: &str, parent: &Path) -> io::Result<TempDir> {
    tempfile::Builder::new()
        .prefix(prefix)
        .permissions(Permissions::from_mode(0o700))
        .tempdir_in(parent)
}

/// Reaches the open file itself, whatever its old path names now. A child process can use it as
/// its working directory.
fn descriptor_path(file: &File) -> PathBuf {
    format!("/proc/self/fd/{}", file.as_raw_fd()).into()
}

/// Planned test binaries that this build did not produce.
fn foreign_binaries(output: &BuildOutput, plan: &TestPlan<'_>) -> BTreeSet<TestBinaryId> {
    let binaries = plan.suite().binaries();
    let built: BTreeSet<_> = output
        .artifacts
        .iter()
        .map(|artifact| (&artifact.id, &artifact.path))
        .collect();
    let planned: BTreeSet<_> = plan.tests().iter().map(|test| &test.binary).collect();
    planned
        .into_iter()
        .filter(|id| !built.contains(&(&ArtifactId::Test((*id).clone()), &binaries[id].path)))
        .cloned()
        .collect()
}

/// The run gave no complete evidence. No coverage is returned.
#[derive(Debug)]
pub enum CollectError {
    Io(io::Error),
    /// The plan names test binaries that the instrumented build did not produce.
    OtherBuild(BTreeSet<TestBinaryId>),
    /// This setting already configures a target runner for a platform under test.
    RunnerConflict(String),
    /// Nextest wrote no JUnit report for this run.
    NoReport {
        status: ExitStatus,
        path: PathBuf,
    },
    InvalidReport {
        status: ExitStatus,
        path: PathBuf,
        reason: String,
    },
    Mismatch(Box<RunMismatch>),
    /// For the report of the user's profile, nextest would write or create `path`, which is the
    /// baseline or a file that belongs to it.
    ReportConflict {
        profile: String,
        path: PathBuf,
        baseline: PathBuf,
    },
    /// The user's profile names something that is not a regular file for its report.
    UnusableReport {
        profile: String,
        path: PathBuf,
    },
    /// Nothing shows whether the report would do so.
    Store(StoreError),
}

impl From<io::Error> for CollectError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl fmt::Display for CollectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "could not collect coverage: {error}"),
            Self::OtherBuild(binaries) => {
                f.write_str("the instrumented build did not produce these test binaries:")?;
                for binary in binaries {
                    write!(f, " {}", binary.nextest_id)?;
                }
                f.write_str(". Use the same packages, targets and features for both")
            }
            Self::RunnerConflict(setting) => write!(
                f,
                "{setting} already sets a target runner. Collection needs its own. \
                 Remove the setting while collecting"
            ),
            Self::NoReport { status, path } => write!(
                f,
                "nextest ({status}) reported no test results in {}",
                path.display()
            ),
            Self::InvalidReport {
                status,
                path,
                reason,
            } => write!(
                f,
                "cannot use the results of nextest ({status}) in {}: {reason}",
                path.display()
            ),
            Self::Mismatch(mismatch) => mismatch.fmt(f),
            Self::ReportConflict {
                profile,
                path,
                baseline,
            } => write!(
                f,
                "for the JUnit report of its profile `{profile}`, nextest would create or replace \
                 {}, which belongs to the baseline at {}",
                path.display(),
                baseline.display()
            ),
            Self::UnusableReport { profile, path } => write!(
                f,
                "nextest would write the JUnit report of its profile `{profile}` to {}, which is \
                 not a regular file",
                path.display()
            ),
            Self::Store(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for CollectError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Store(error) => Some(error),
            _ => None,
        }
    }
}
