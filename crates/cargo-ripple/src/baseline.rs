//! Everything one published snapshot holds, as a value that collection builds and the store
//! publishes whole.

mod context;
pub(crate) mod current;
pub(crate) mod fit;
pub(crate) mod history;
mod identity;
mod scripts;
mod settings;
pub mod store;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

pub use context::{Context, InputName, Mismatch, UnknownInput, Value};
pub use current::{ContextError, CurrentInputs};
pub use fit::{Differences, FitError};
pub use history::Relation;
pub use identity::Identity;
pub use scripts::{BuildScripts, ScriptInputs};

use crate::build::ArtifactId;
use crate::collection::{AttemptCoverage, Coverage};
use crate::items::workspace::{Input, WorkspaceSnapshot};
use crate::items::{ItemHash, ItemId, SourcePath};
use crate::nextest::TestId;
use crate::report::listed;

/// The version of the database format. It covers this model and how the identity is computed.
pub const FORMAT_VERSION: u32 = 4;

// @mara implements ADR-BASELINE-VALUE
#[derive(Clone, Debug)]
pub struct Baseline {
    /// The Cargo workspace relative to the reported root, as in
    /// [`WorkspaceSnapshot::workspace`]. Every stored path is relative to that root.
    pub path_base: PathBuf,
    pub context: Context,
    pub refresh: Refresh,
    /// Every input at the last successful refresh. Changes are found against these.
    pub inputs: BTreeMap<SourcePath, Input>,
    /// What the build scripts read at the last successful refresh.
    pub scripts: BuildScripts,
    /// Inputs that the last refresh compiled, with the directories of the packages that compile
    /// them, as in [`LocalPackages`]. It holds every input that is no Rust file, every symbolic link
    /// on the way to a compiled file, and each Rust file that another package than the nearest one
    /// compiles. The compiler does not tell source from the text of `include_str!`.
    ///
    /// [`LocalPackages`]: crate::config::LocalPackages
    pub compiled: BTreeMap<SourcePath, BTreeSet<PathBuf>>,
    /// Each link in [`Self::compiled`]. The input at such a path holds the content of the file,
    /// which also differs after an edit to that file.
    pub links: BTreeMap<SourcePath, Link>,
    pub tests: BTreeMap<TestId, TestEvidence>,
}

/// A symbolic link on the way to a compiled file.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Link {
    /// As [`link_target`] returns it.
    pub target: PathBuf,
    /// Whether the compiler read Rust through the link: a file with the extension `rs`, or one in
    /// which a test has hits.
    pub leads_to_rust: bool,
}

/// The text of the link at `path` below the canonical `root`. An absolute path below `root` is given
/// as the relative one that leads to the same place, so it does not depend on the checkout. `None`
/// if there is no link.
// @mara implements ADR-EVIDENCE-IDENTITY
pub(crate) fn link_target(root: &Path, path: &SourcePath) -> Option<PathBuf> {
    let link = root.join(path.as_path());
    let target = fs::read_link(&link).ok()?;
    Some(match target.strip_prefix(root) {
        Ok(below) => current::relative(link.parent()?, root).join(below),
        Err(_) => target,
    })
}

/// The last successful refresh.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Refresh {
    /// Seconds since the Unix epoch. The identity leaves this out.
    pub at: u64,
    /// `None` without Git.
    pub revision: Option<Revision>,
}

/// What `status` reports. A reader gets it without loading the coverage.
///
/// A stored snapshot always has [`FORMAT_VERSION`]. The store reports any other version as an
/// error before it reads the rest.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Header {
    pub identity: Identity,
    pub path_base: PathBuf,
    pub context: Context,
    pub refresh: Refresh,
    /// The revisions of the collections that supplied the coverage of at least one test.
    pub origins: BTreeSet<Revision>,
    /// The tests without complete coverage, each with what is known to be lost.
    pub gaps: BTreeMap<TestId, Gaps>,
    /// Every program that at least one test ran.
    pub programs: BTreeSet<ArtifactId>,
}

/// A full Git object ID in lowercase hexadecimal.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Revision(String);

impl Revision {
    /// Accept 40 digits for SHA-1 and 64 for SHA-256.
    pub fn new(id: &str) -> Option<Self> {
        let hex = id
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
        (hex && matches!(id.len(), 40 | 64)).then(|| Self(id.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TestEvidence {
    pub coverage: TestCoverage,
    /// The revision of the collection that ran the test. A later refresh keeps it. `None`
    /// without Git.
    pub origin: Option<Revision>,
}

/// Only `Complete` can support leaving a test out.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TestCoverage {
    Complete(Hits),
    /// These hits are real, but others are known to be lost.
    Incomplete {
        known: Hits,
        gaps: Gaps,
    },
    /// No attempt left a usable profile.
    Missing {
        gaps: Gaps,
    },
}

/// The reasons why a test lacks complete coverage. There is always at least one.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Gaps(BTreeSet<Gap>);

impl Gaps {
    /// `None` without a gap.
    pub fn new(gaps: impl IntoIterator<Item = Gap>) -> Option<Self> {
        let gaps: BTreeSet<_> = gaps.into_iter().collect();
        (!gaps.is_empty()).then_some(Self(gaps))
    }

    pub fn as_set(&self) -> &BTreeSet<Gap> {
        &self.0
    }
}

/// Why hits are lost. The same loss gives the same value on every machine. A diagnostic that
/// names a local file or a process belongs in the output of the collection.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Gap {
    /// An attempt left no profile.
    NoProfile,
    /// An attempt left profiles, and none of them was usable.
    UnusableProfile,
    /// An attempt kept some hits and is known to have lost others. The collection reports why.
    LostHits,
    /// A hit matches no compiled file, for example after `--remap-path-prefix`. Nothing tells
    /// which input ran.
    UnresolvedSource,
    /// A hit names a compiled file outside the root. No input can stand for that file.
    OutsideRoot,
}

/// What a test and the programs it started ran, in portable terms.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Hits {
    /// Each item with the hash of every definition that shared its ID when the test ran.
    pub items: BTreeMap<ItemId, BTreeSet<ItemHash>>,
    pub programs: BTreeSet<ArtifactId>,
    /// Files with hits that name no item. Any change to one of them can affect the test.
    pub files: BTreeSet<SourcePath>,
}

impl Hits {
    /// Every file with a hit.
    pub(crate) fn sources(&self) -> impl Iterator<Item = &SourcePath> {
        self.items.keys().map(|id| &id.source).chain(&self.files)
    }
}

impl Gap {
    /// The stable code in the database and the reports.
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::NoProfile => "no-profile",
            Self::UnusableProfile => "unusable-profile",
            Self::LostHits => "lost-hits",
            Self::UnresolvedSource => "unresolved-source",
            Self::OutsideRoot => "outside-root",
        }
    }
}

impl Baseline {
    /// The links that lead elsewhere now, or that are gone, below the canonical `root`.
    // @mara implements ADR-CHANGE-EFFECTS
    pub(crate) fn relinked(&self, root: &Path) -> impl Iterator<Item = &SourcePath> {
        let links = self.links.iter();
        let changed = links
            .filter(move |(path, link)| link_target(root, path).as_ref() != Some(&link.target));
        changed.map(|(path, _)| path)
    }

    /// The same evidence gives the same identity on every machine.
    // @mara implements ADR-EVIDENCE-IDENTITY
    pub fn identity(&self) -> Identity {
        identity::of(self)
    }

    pub fn header(&self) -> Header {
        let mut gaps = BTreeMap::new();
        let mut programs = BTreeSet::new();
        for (test, evidence) in &self.tests {
            let (hits, lost) = (evidence.coverage.known(), evidence.coverage.gaps());
            programs.extend(hits.into_iter().flat_map(|hits| &hits.programs).cloned());
            if let Some(lost) = lost {
                gaps.insert(test.clone(), lost.clone());
            }
        }
        let origins = self
            .tests
            .values()
            .filter_map(|evidence| evidence.origin.clone());
        Header {
            identity: self.identity(),
            path_base: self.path_base.clone(),
            context: self.context.clone(),
            refresh: self.refresh.clone(),
            origins: origins.collect(),
            gaps,
            programs,
        }
    }
}

impl TestCoverage {
    /// The hits that are certain. `None` if no attempt left a usable profile.
    pub fn known(&self) -> Option<&Hits> {
        match self {
            Self::Complete(hits) | Self::Incomplete { known: hits, .. } => Some(hits),
            Self::Missing { .. } => None,
        }
    }

    /// `None` for complete coverage.
    pub fn gaps(&self) -> Option<&Gaps> {
        match self {
            Self::Complete(_) => None,
            Self::Incomplete { gaps, .. } | Self::Missing { gaps } => Some(gaps),
        }
    }

    /// Combine the attempts of one test. `snapshot` holds the sources that the build compiled.
    ///
    /// A retry can take another path through the code, so the hits of all attempts count. One
    /// attempt with lost hits makes the whole test incomplete.
    pub fn of(attempts: &[AttemptCoverage], snapshot: &WorkspaceSnapshot) -> Self {
        Self::with_losses(attempts, snapshot).0
    }

    /// The same, with the reason for every gap. The gaps are exactly those of the losses.
    pub(crate) fn with_losses(
        attempts: &[AttemptCoverage],
        snapshot: &WorkspaceSnapshot,
    ) -> (Self, Vec<Loss>) {
        let mut known = Hits::default();
        let mut usable = false;
        let mut losses = Vec::new();
        for (index, attempt) in attempts.iter().enumerate() {
            let mut lose = |gap, reason| {
                losses.push(Loss {
                    attempt: index + 1,
                    gap,
                    reason,
                });
            };
            let coverage = match attempt {
                AttemptCoverage::Recorded(coverage) => coverage,
                AttemptCoverage::Incomplete { known, reason } => {
                    lose(Gap::LostHits, reason.clone());
                    known
                }
                AttemptCoverage::Missing => {
                    lose(Gap::NoProfile, "the test left no profile".into());
                    continue;
                }
                AttemptCoverage::Unusable(reason) => {
                    lose(Gap::UnusableProfile, reason.clone());
                    continue;
                }
            };
            usable = true;
            if !coverage.unresolved.is_empty() {
                let files = listed(coverage.unresolved.iter().map(|path| path.display()));
                let reason = format!("no compiled file matches {files}");
                lose(Gap::UnresolvedSource, reason);
            }
            let outside = known.add(coverage, snapshot);
            if !outside.is_empty() {
                let files = listed(outside.iter().map(|path| path.display()));
                let root = snapshot.root.display();
                let reason = format!("the hits in {files} lie outside {root}");
                lose(Gap::OutsideRoot, reason);
            }
        }
        if attempts.is_empty() {
            losses.push(Loss {
                attempt: 1,
                gap: Gap::NoProfile,
                reason: "the test did not start".into(),
            });
        }
        let gaps = Gaps::new(losses.iter().map(|loss| loss.gap));
        let coverage = match (usable, gaps) {
            (_, None) => Self::Complete(known),
            (true, Some(gaps)) => Self::Incomplete { known, gaps },
            (false, Some(gaps)) => Self::Missing { gaps },
        };
        (coverage, losses)
    }
}

/// Why one attempt has a gap. The reason can name local files, so no baseline holds it.
#[derive(Debug)]
pub(crate) struct Loss {
    /// Retries count from 1.
    pub attempt: usize,
    pub gap: Gap,
    pub reason: String,
}

impl Hits {
    /// Returns the compiled files with hits outside the root, which nothing here can record.
    fn add<'a>(&mut self, coverage: &'a Coverage, snapshot: &WorkspaceSnapshot) -> Vec<&'a Path> {
        for id in &coverage.items {
            let hashes: BTreeSet<_> = match snapshot.inputs.get(&id.source) {
                Some(Input::Rust(source)) => source
                    .items
                    .iter()
                    .flat_map(|items| &items.functions)
                    .filter(|function| function.item.id == *id)
                    .map(|function| function.item.hash.clone())
                    .collect(),
                _ => BTreeSet::new(),
            };
            if hashes.is_empty() {
                // The snapshot does not know the item. The file still names where the test ran.
                self.files.insert(id.source.clone());
            } else {
                self.items.entry(id.clone()).or_default().extend(hashes);
            }
        }
        self.programs.extend(coverage.programs.iter().cloned());
        let mut outside = Vec::new();
        for path in &coverage.unmapped {
            let relative = path.strip_prefix(&snapshot.root).ok();
            match relative.and_then(SourcePath::new) {
                Some(file) => drop(self.files.insert(file)),
                None => outside.push(path.as_path()),
            }
        }
        outside
    }
}
