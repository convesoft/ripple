//! What a baseline holds and whether it fits the requested suite. Nothing here writes or builds.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde::ser::{SerializeStruct, Serializer};

use crate::baseline::history::Checkout;
use crate::baseline::store::{DEFAULT_PATH, StoreError, read_header};
use crate::baseline::{
    Context, ContextError, FORMAT_VERSION, Header, Mismatch, Relation, Revision,
};
use crate::build::ArtifactId;
use crate::config::{ConfigError, Workspace};
use crate::items::workspace::{PathBase, SnapshotError};
use crate::nextest::Nextest;
use crate::report::{Content, Failure, FailureCode, PreviousBaseline, Report};

/// Only [`status`] makes one and puts it into a report, so the outcome always fits the state. It
/// cannot be cloned, since a copy could go into a report with another outcome.
// @mara implements REQ-STATUS
#[derive(Debug, Serialize)]
#[non_exhaustive]
pub struct Status {
    /// The file that was inspected.
    pub baseline: String,
    #[serde(flatten)]
    pub state: State,
}

// @mara implements ADR-STATUS-STATES
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum State {
    Missing,
    Usable(Box<Evidence>),
    Incompatible {
        reasons: Reasons,
        #[serde(flatten)]
        evidence: Box<Evidence>,
    },
    Unreadable(Problem),
}

/// Why a baseline does not fit. There is always at least one reason.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Reasons(Vec<Reason>);

impl Reasons {
    /// `None` without a reason.
    pub fn new(reasons: Vec<Reason>) -> Option<Self> {
        (!reasons.is_empty()).then_some(Self(reasons))
    }

    pub fn as_slice(&self) -> &[Reason] {
        &self.0
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "problem", rename_all = "kebab-case")]
pub enum Problem {
    Inaccessible,
    NotABaseline,
    /// Another Ripple wrote the file, with this format version.
    OtherFormat {
        format: i32,
    },
    Damaged,
    /// Another program left a journal beside the file.
    Unsettled,
}

/// One input that differs. `None` means that the side lacks the input.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Reason {
    /// `path-base` or the name of a context input.
    pub input: String,
    pub baseline: Option<String>,
    pub current: Option<String>,
    pub explanation: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Evidence {
    pub identity: String,
    pub format: u32,
    /// The Cargo workspace relative to the reported root. Empty when they are the same.
    pub path_base: String,
    /// `None` without Git or before the first commit.
    pub current_revision: Option<String>,
    pub refresh: RefreshPoint,
    /// The collections that supplied the coverage of at least one test.
    pub origins: Vec<Commit>,
    pub context: Vec<Input>,
    /// Every test without complete coverage.
    pub gaps: Vec<TestGaps>,
    /// Every program that at least one test ran.
    pub programs: Vec<Program>,
}

/// The last successful refresh, which changes are compared with.
#[derive(Clone, Debug, Serialize)]
pub struct RefreshPoint {
    /// Seconds since the Unix epoch.
    pub at: u64,
    pub age_seconds: u64,
    pub commit: Option<Commit>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Commit {
    pub revision: String,
    /// What the commit is to the current revision, with the number of commits in between.
    #[serde(flatten)]
    pub relation: Relation,
}

#[derive(Clone, Debug, Serialize)]
pub struct Input {
    pub input: String,
    pub value: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct TestGaps {
    pub package: String,
    pub binary: String,
    pub test: String,
    pub gaps: Vec<&'static str>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Program {
    pub kind: &'static str,
    pub package: String,
    pub name: String,
}

impl Content for Status {
    const NAME: &'static str = "status";
    const VERSION: u32 = 1;
}

/// Inspect the baseline at `path`, or at its usual place, for the suite that `nextest` requests.
// @mara implements REQ-READ-ONLY
pub fn status(nextest: &Nextest, path: Option<&Path>) -> Report<Status> {
    match inspect(nextest, path) {
        Ok(status) => Report::success(status),
        Err(Stop::Unreadable(file, error)) => {
            let content = Status {
                baseline: file.display().to_string(),
                state: State::unreadable(&error),
            };
            let failure = failure(
                error.reason(),
                format!("{}.", error.recovery()),
                PreviousBaseline::Unverified,
            );
            Report::failed(failure, Some(content))
        }
        Err(Stop::Workspace(error, baseline)) => Report::failed(
            failure(
                error.to_string(),
                "Correct the workspace or its manifest, then try again.".into(),
                baseline,
            ),
            None,
        ),
        Err(Stop::Checkout(error)) => Report::failed(
            failure(
                error.to_string(),
                "Make the checkout readable, then try again.".into(),
                PreviousBaseline::Intact,
            ),
            None,
        ),
        Err(Stop::Context(error)) => Report::failed(
            failure(
                format!("cannot find out the current inputs: {error}"),
                "Correct the named tool or file, then try again.".into(),
                PreviousBaseline::Intact,
            ),
            None,
        ),
    }
}

/// Why an inspection reached no answer.
enum Stop {
    Workspace(ConfigError, PreviousBaseline),
    Unreadable(PathBuf, StoreError),
    Checkout(SnapshotError),
    Context(ContextError),
}

/// A missing baseline is an answer without the current inputs, since nothing is compared with them.
/// The collection that follows meets any error in them itself.
// @mara implements ADR-STATUS-STATES
fn inspect(nextest: &Nextest, path: Option<&Path>) -> Result<Status, Stop> {
    let read = |baseline| {
        let workspace = Workspace::read(nextest);
        workspace.map_err(|error| Stop::Workspace(error, baseline))
    };
    // Only the usual place takes a call to Cargo to find.
    let (file, workspace) = match path {
        Some(path) => (nextest.working_directory.join(path), None),
        None => {
            let workspace = read(PreviousBaseline::Unverified)?;
            (workspace.root.join(DEFAULT_PATH), Some(workspace))
        }
    };
    let baseline = file.display().to_string();
    let header = match read_header(&file) {
        Ok(Some(header)) => header,
        Ok(None) => {
            let state = State::Missing;
            return Ok(Status { baseline, state });
        }
        Err(error) => return Err(Stop::Unreadable(file, error)),
    };

    let workspace = workspace.map_or_else(|| read(PreviousBaseline::Intact), Ok)?;
    let base = PathBase::of(&workspace.root).map_err(Stop::Checkout)?;
    let checkout = Checkout::open(&base).map_err(Stop::Checkout)?;
    let current = Context::current(nextest, &workspace, &base.root).map_err(Stop::Context)?;
    let moved = (header.path_base != base.workspace)
        .then(|| Reason::path_base(&header.path_base, &base.workspace));
    let differences = header.context.differences(&current);
    let reasons = moved
        .into_iter()
        .chain(differences.iter().map(Reason::input));
    let evidence = Box::new(Evidence::of(&header, checkout.as_ref()));
    let state = match Reasons::new(reasons.collect()) {
        None => State::Usable(evidence),
        Some(reasons) => State::Incompatible { reasons, evidence },
    };
    Ok(Status { baseline, state })
}

fn failure(reason: String, recovery: String, previous_baseline: PreviousBaseline) -> Failure {
    Failure {
        code: FailureCode::Error,
        reason,
        recovery,
        previous_baseline,
    }
}

impl State {
    fn unreadable(error: &StoreError) -> Self {
        Self::Unreadable(match error {
            StoreError::NotABaseline(_) => Problem::NotABaseline,
            StoreError::Version { found, .. } => Problem::OtherFormat { format: *found },
            StoreError::Damaged { .. } => Problem::Damaged,
            StoreError::Unsettled { .. } => Problem::Unsettled,
            // Only a writer returns the last three.
            StoreError::Io { .. }
            | StoreError::Write { .. }
            | StoreError::Cancelled(_)
            | StoreError::Stale { .. } => Problem::Inaccessible,
        })
    }
}

impl Reason {
    fn path_base(baseline: &Path, current: &Path) -> Self {
        let place = |path: &Path| match path.as_os_str().is_empty() {
            true => "at the root".to_owned(),
            false => format!("in `{}` below the root", path.display()),
        };
        Self {
            input: "path-base".into(),
            baseline: Some(baseline.display().to_string()),
            current: Some(current.display().to_string()),
            explanation: format!(
                "the Cargo workspace was {} at the collection and is now {}",
                place(baseline),
                place(current)
            ),
        }
    }

    fn input(mismatch: &Mismatch) -> Self {
        Self {
            input: mismatch.input.to_string(),
            baseline: mismatch.baseline.as_ref().map(ToString::to_string),
            current: mismatch.current.as_ref().map(ToString::to_string),
            explanation: mismatch.to_string(),
        }
    }
}

impl Evidence {
    pub(crate) fn of(header: &Header, checkout: Option<&Checkout>) -> Self {
        let commit = |revision: &Revision| Commit::of(revision, checkout);
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let now = now.map_or(0, |elapsed| elapsed.as_secs());
        let context = header.context.0.iter().map(|(input, value)| Input {
            input: input.to_string(),
            value: value.to_string(),
        });
        let gaps = header.gaps.iter().map(|(test, gaps)| TestGaps {
            package: test.binary.package.0.clone(),
            binary: test.binary.nextest_id.clone(),
            test: test.name.clone(),
            gaps: gaps.as_set().iter().map(|gap| gap.code()).collect(),
        });
        Self {
            identity: header.identity.to_string(),
            // The store reads no other version.
            format: FORMAT_VERSION,
            path_base: header.path_base.display().to_string(),
            current_revision: checkout
                .and_then(|checkout| checkout.head.as_ref())
                .map(|head| head.as_str().to_owned()),
            refresh: RefreshPoint {
                at: header.refresh.at,
                // The clock of the machine that collected can be ahead.
                age_seconds: now.saturating_sub(header.refresh.at),
                commit: header.refresh.revision.as_ref().map(commit),
            },
            origins: header.origins.iter().map(commit).collect(),
            context: context.collect(),
            gaps: gaps.collect(),
            programs: header.programs.iter().map(Program::of).collect(),
        }
    }
}

impl Commit {
    fn of(revision: &Revision, checkout: Option<&Checkout>) -> Self {
        Self {
            revision: revision.as_str().to_owned(),
            relation: checkout.map_or(Relation::Unknown, |checkout| checkout.relation(revision)),
        }
    }
}

impl Relation {
    fn code(self) -> &'static str {
        match self {
            Self::Same => "same",
            Self::Ancestor { .. } => "ancestor",
            Self::Descendant { .. } => "descendant",
            Self::Diverged => "diverged",
            Self::Unknown => "unknown",
        }
    }

    fn distance(self) -> Option<u64> {
        match self {
            Self::Same => Some(0),
            Self::Ancestor { distance } | Self::Descendant { distance } => distance,
            Self::Diverged | Self::Unknown => None,
        }
    }
}

/// Two fields, `relation` and `distance`. An unknown distance is null.
impl Serialize for Relation {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut fields = serializer.serialize_struct("Relation", 2)?;
        fields.serialize_field("relation", self.code())?;
        fields.serialize_field("distance", &self.distance())?;
        fields.end()
    }
}

impl Program {
    fn of(id: &ArtifactId) -> Self {
        let (kind, package, name) = id.parts();
        Self {
            kind,
            package: package.0.clone(),
            name: name.to_owned(),
        }
    }
}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "baseline: {}\nstate: ", self.baseline)?;
        match &self.state {
            State::Missing => f.write_str("missing"),
            State::Unreadable(_) => f.write_str("unreadable"),
            State::Usable(evidence) => write!(f, "usable\n{evidence}"),
            State::Incompatible { reasons, evidence } => {
                f.write_str("incompatible")?;
                for reason in reasons.as_slice() {
                    write!(f, "\n  {}", reason.explanation)?;
                }
                write!(f, "\n{evidence}")
            }
        }
    }
}

impl fmt::Display for Evidence {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "identity: {}", self.identity)?;
        write!(f, "refreshed: {} seconds ago", self.refresh.age_seconds)?;
        if let Some(commit) = &self.refresh.commit {
            write!(f, " at {commit}")?;
        }
        for origin in &self.origins {
            write!(f, "\ncoverage from: {origin}")?;
        }
        let mut kinds = BTreeMap::<_, Vec<_>>::new();
        for program in &self.programs {
            kinds.entry(program.kind).or_default().push(&*program.name);
        }
        for (kind, names) in kinds {
            write!(f, "\nobserved {kind} programs: {}", names.join(", "))?;
        }
        for test in &self.gaps {
            write!(
                f,
                "\nincomplete coverage: {} {} ({})",
                test.binary,
                test.test,
                test.gaps.join(", ")
            )?;
        }
        Ok(())
    }
}

impl fmt::Display for Commit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({}", self.revision, self.relation.code())?;
        if let Some(distance) = self.relation.distance().filter(|distance| *distance > 0) {
            write!(f, ", distance {distance}")?;
        }
        f.write_str(")")
    }
}
