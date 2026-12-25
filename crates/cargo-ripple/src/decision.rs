//! Finds the baseline, compares the workspace with it, and decides which tests to run. `select`
//! reports the decision, and `run` carries it out. Nothing here writes to the baseline or prints.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::baseline::fit::{Differences, Fit, FitError, Place};
use crate::baseline::store::{BaselineFiles, StoreError, load};
use crate::baseline::{Baseline, Identity};
use crate::config::{Configuration, RuleError, RuleMatch};
use crate::items::SourcePath;
use crate::items::workspace::{InputChange, PathBaseMismatch, WorkspaceSnapshot};
use crate::nextest::{DiscoveryError, Nextest, TestId, TestSuite};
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
/// Only a bounded set of changes reaches the build, which nextest needs to list the tests.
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
        Ok(Err(differences)) => {
            let answer = Ok(Answer::FullSuite(Fallback::Incompatible(differences)));
            return Ok(then(without_changes(file, identity, answer)));
        }
        Err(stop) => return Ok(then(without_changes(file, identity, Err(stop)))),
    };
    let mut suite = None;
    let (effects, answer) = compared.select(nextest, &baseline, &mut suite);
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

/// Build the tests that `nextest` requests and list them.
pub(crate) fn list(nextest: &Nextest) -> Result<TestSuite, DiscoveryError> {
    // Unsorted, the caller's filters would count as part of the build and of each rule.
    let request = nextest.for_listing().map_err(DiscoveryError::Unsupported)?;
    request.discover()
}

/// The workspace compared with a baseline that fits.
struct Compared {
    fit: Fit,
    now: WorkspaceSnapshot,
    changes: BTreeMap<SourcePath, InputChange>,
    explained: BTreeSet<SourcePath>,
}

impl Compared {
    /// The inner error says why the baseline does not fit.
    fn of(
        nextest: &Nextest,
        place: Place,
        baseline: &Baseline,
    ) -> Result<Result<Self, Differences>, Stop> {
        let own = BaselineFiles::of(&place.file).map_err(Stop::Unreadable)?;
        let fit = place.check(nextest, &baseline.path_base, &baseline.context);
        let mut fit = fit.map_err(Stop::Unknown)?;
        if let Some(differences) = fit.differences.take() {
            return Ok(Err(differences));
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
        let changes = before.changes_to(&now).map_err(Stop::Moved)?;
        let explained = fit.workspace.configuration.explained(changes.keys());
        Ok(Ok(Self {
            fit,
            now,
            changes,
            explained,
        }))
    }

    /// Leaves the suite in `listed` if this lists the tests.
    fn select<'a>(
        &'a self,
        nextest: &Nextest,
        baseline: &'a Baseline,
        listed: &mut Option<TestSuite>,
    ) -> (
        BTreeMap<&'a SourcePath, PathEffect<'a>>,
        Result<Answer<'a>, Stop>,
    ) {
        let configuration = &self.fit.workspace.configuration;
        let comparison = Comparison {
            baseline,
            current: &self.now.inputs,
            changes: &self.changes,
            context_files: &self.fit.inputs.files,
            explained: &self.explained,
            packages: &self.fit.inputs.packages,
        };
        let list_eligible = || {
            let suite = listed.insert(list(nextest).map_err(Stop::Discovery)?);
            let rules = configuration.matches(suite, self.changes.keys());
            Ok(Listing {
                eligible: suite.eligible().clone(),
                rules: rules.map_err(Stop::Rule)?,
            })
        };
        match select(comparison, list_eligible) {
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
