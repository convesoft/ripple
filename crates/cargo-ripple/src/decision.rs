//! Finds the baseline, compares the workspace with it, and decides which tests to run. `select`
//! reports the decision, `run` carries it out, and `collect --diff` refreshes what it names. Nothing
//! here writes to the baseline or prints.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::baseline::fit::{Differences, Fit, FitError, Place};
use crate::baseline::store::{BaselineFiles, StoreError, load};
use crate::baseline::{Baseline, Context, Identity};
use crate::config::{Configuration, RuleError, RuleMatch};
use crate::items::SourcePath;
use crate::items::changes::SourceChanges;
use crate::items::workspace::{Input, InputChange, Outputs, PathBaseMismatch, WorkspaceSnapshot};
use crate::nextest::{DiscoveryError, Nextest, Presence, Protected, TestId, TestSuite};
use crate::selection::{self, Comparison, Listing, PathEffect, Reasons, Unlisted, select};

/// The answer, with everything that was found out before it.
#[derive(Debug)]
pub struct Decision<'a> {
    /// Where the baseline is, or would be.
    pub file: PathBuf,
    /// `None` unless a baseline was read.
    pub identity: Option<Identity>,
    /// Every changed path. `None` unless the inputs were compared.
    pub changes: Option<Changes<'a>>,
    /// Every test in [`Answer::Tests`] is eligible in it. `None` if no test was listed.
    pub suite: Option<TestSuite>,
    pub answer: Result<Answer<'a>, Stop>,
}

pub type Changes<'a> = BTreeMap<&'a SourcePath, (&'a InputChange, PathEffect<'a>)>;

#[derive(Debug)]
pub enum Answer<'a> {
    Tests {
        /// Every selected test. An eligible test that is not here has no reason to run.
        tests: BTreeMap<TestId, Reasons<'a>>,
        /// The rules that [`selection::Reason::PathRule`] refers to.
        rules: Vec<RuleMatch>,
        /// Holds the rules that `rules` refers to.
        configuration: &'a Configuration,
    },
    /// Run whatever the caller requested.
    FullSuite(Fallback),
}

/// Why no safe selection exists.
#[derive(Debug)]
pub enum Fallback {
    MissingBaseline,
    /// Another version of Ripple wrote the file. The error is always [`StoreError::Version`].
    OtherFormat(StoreError),
    Incompatible(Differences),
    /// At least one changed path is unbounded.
    UnboundedChange,
}

/// Why there is no answer. It never stands for an empty selection.
#[derive(Debug)]
pub enum Stop {
    Unreadable(StoreError),
    Unknown(FitError),
    /// The path base changed while it was compared.
    Moved(PathBaseMismatch),
    Discovery(DiscoveryError),
    Rule(RuleError),
}

/// Decide for the suite that `nextest` requests, with the baseline at `path` or at its usual place.
/// The decision borrows from the baseline, so `then` receives it. The error means that the usual
/// place is unknown.
///
/// Nextest needs a build to list the tests. An unbounded change gets there only if a rule matches a
/// changed path, so that nextest checks its filterset.
// @mara implements REQ-RUN-PLAN
// @mara implements REQ-READ-ONLY
// @mara implements ADR-SELECT-REPORT
pub fn decide<T>(
    nextest: &Nextest,
    path: Option<&Path>,
    then: impl FnOnce(Decision<'_>) -> T,
) -> Result<T, FitError> {
    let without_changes = |file, identity, answer| Decision {
        file,
        identity,
        changes: None,
        suite: None,
        answer,
    };
    let place = Place::find(nextest, path)?;
    let file = place.file.clone();
    let baseline = match load(&file) {
        Ok(Some(baseline)) => baseline,
        other => {
            let answer = match other {
                Err(error @ StoreError::Version { .. }) => {
                    Ok(Answer::FullSuite(Fallback::OtherFormat(error)))
                }
                Err(error) => Err(Stop::Unreadable(error)),
                Ok(_) => Ok(Answer::FullSuite(Fallback::MissingBaseline)),
            };
            return Ok(then(without_changes(file, None, answer)));
        }
    };
    let identity = Some(baseline.identity());
    let compared = match Compared::of(nextest, place, &baseline) {
        Ok(Ok(compared)) => compared,
        Ok(Err(unfit)) => {
            let answer = Ok(Answer::FullSuite(Fallback::Incompatible(unfit.differences)));
            return Ok(then(without_changes(file, identity, answer)));
        }
        Err(stop) => return Ok(then(without_changes(file, identity, Err(stop)))),
    };
    let mut suite = None;
    let (effects, answer) = compared.select(&baseline, Judged::Eligible, &mut suite, || {
        list(nextest, &compared.fit.workspace.root, &file).map_err(Stop::Discovery)
    });
    let effects = effects.into_iter();
    let changes = effects.map(|(path, effect)| (path, (&compared.changes[path], effect)));
    Ok(then(Decision {
        file,
        identity,
        changes: Some(changes.collect()),
        suite,
        answer,
    }))
}

/// Build the tests that `nextest` requests and list them, unless that would damage `baseline`.
pub(crate) fn list(
    nextest: &Nextest,
    workspace: &Path,
    baseline: &Path,
) -> Result<TestSuite, DiscoveryError> {
    // Unsorted, the caller's filters would count as part of the build and of each rule.
    let request = nextest.for_listing().map_err(DiscoveryError::Unsupported)?;
    request.discover_beside(Some(Protected {
        baseline: baseline.into(),
        workspace: workspace.into(),
    }))
}

/// The tests that a decision gives a verdict.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Judged {
    Eligible,
    /// Also the stored tests that the request excludes.
    Stored,
}

/// A baseline that does not fit, with the current context.
pub(crate) struct Unfit {
    pub differences: Differences,
    pub context: Context,
}

/// The workspace compared with a baseline that fits.
pub(crate) struct Compared {
    fit: Fit,
    now: WorkspaceSnapshot,
    changes: BTreeMap<SourcePath, InputChange>,
    explained: BTreeSet<SourcePath>,
    silencing: BTreeMap<SourcePath, Vec<String>>,
    relinked: BTreeSet<SourcePath>,
}

impl Compared {
    /// The inner error says why the baseline does not fit.
    pub fn of(
        nextest: &Nextest,
        place: Place,
        baseline: &Baseline,
    ) -> Result<Result<Self, Unfit>, Stop> {
        let own = BaselineFiles::of(&place.file).map_err(Stop::Unreadable)?;
        let fit = place.check(nextest, &baseline.path_base, &baseline.context);
        let mut fit = fit.map_err(Stop::Unknown)?;
        if let Some(differences) = fit.differences.take() {
            return Ok(Err(Unfit {
                differences,
                context: fit.inputs.context,
            }));
        }
        let before = WorkspaceSnapshot {
            root: fit.base.root.clone(),
            workspace: baseline.path_base.clone(),
            inputs: baseline.inputs.clone(),
            baseline_files: BTreeSet::new(),
        };
        let (root, outputs) = (&fit.workspace.root, &fit.workspace.output_directories);
        let now = WorkspaceSnapshot::capture(root, Some(&before), Some(&own), outputs);
        let now = now.map_err(|error| Stop::Unknown(FitError::Checkout(error)))?;
        let mut changes = before.changes_to(&now).map_err(Stop::Moved)?;
        // @mara implements ADR-COLLECTION-INPUTS
        let known = &baseline.scripts.unlisted;
        let unlisted = baseline
            .scripts
            .read_unlisted(&now, &own, &Outputs::of(outputs));
        for path in known.keys().chain(unlisted.keys()) {
            // The listing covers a file that has become an input.
            if now.inputs.contains_key(path) || own.contains(&now.root.join(path.as_path())) {
                continue;
            }
            let digest = |side: &BTreeMap<_, _>| side.get(path).cloned().map(Input::Other);
            let change = InputChange::between(digest(known).as_ref(), digest(&unlisted).as_ref());
            // A directory can stand in place of a file that was an input.
            if let Some(change) = change {
                changes.entry(path.clone()).or_insert(change);
            }
        }
        // @mara implements ADR-CHANGE-EFFECTS
        let relinked: BTreeSet<_> = baseline.relinked(&now.root).cloned().collect();
        for link in &relinked {
            // Both targets can have the same content.
            let is_rust = matches!(baseline.inputs.get(link), Some(Input::Rust(_)));
            let same = InputChange::Modified(is_rust.then(SourceChanges::default));
            changes.entry(link.clone()).or_insert(same);
        }
        let configuration = &fit.workspace.configuration;
        let explained = configuration.explained(changes.keys());
        let silencing = configuration.silencing(changes.keys());
        Ok(Ok(Self {
            fit,
            now,
            changes,
            explained,
            silencing,
            relinked,
        }))
    }

    /// The inputs that the comparison used.
    pub fn current(&self) -> &WorkspaceSnapshot {
        &self.now
    }

    /// The inputs and the context that the comparison used.
    pub fn into_current(self) -> (WorkspaceSnapshot, Context) {
        (self.now, self.fit.inputs.context)
    }

    /// Calls `list` if every change is bounded or a rule matches one, and leaves the suite in
    /// `listed`.
    pub fn select<'a, E: From<Stop>>(
        &'a self,
        baseline: &'a Baseline,
        judged: Judged,
        listed: &mut Option<TestSuite>,
        list: impl FnOnce() -> Result<TestSuite, E>,
    ) -> (
        BTreeMap<&'a SourcePath, PathEffect<'a>>,
        Result<Answer<'a>, E>,
    ) {
        let configuration = &self.fit.workspace.configuration;
        let comparison = Comparison {
            baseline,
            current: &self.now.inputs,
            changes: &self.changes,
            context_files: &self.fit.inputs.files,
            explained: &self.explained,
            silencing: &self.silencing,
            relinked: &self.relinked,
            packages: &self.fit.inputs.packages,
        };
        let list = || {
            let suite = &*listed.insert(list()?);
            let mut eligible = suite.eligible().clone();
            // A rule must reach an excluded test too.
            if judged == Judged::Stored {
                let stored = baseline.tests.keys();
                let excluded = stored.filter(|test| suite.presence(test) == Presence::Excluded);
                eligible.extend(excluded.cloned());
            }
            let rules = configuration.matches(suite, &eligible, self.changes.keys());
            Ok(Listing {
                eligible,
                rules: rules.map_err(Stop::Rule)?,
            })
        };
        match select(comparison, list) {
            Ok(selection) => {
                let answer = match selection.answer {
                    selection::Answer::FullSuite => Answer::FullSuite(Fallback::UnboundedChange),
                    selection::Answer::Tests { tests, rules } => Answer::Tests {
                        tests,
                        rules,
                        configuration,
                    },
                };
                (selection.changes, Ok(answer))
            }
            Err(Unlisted { changes, error }) => (changes, Err(error)),
        }
    }
}
