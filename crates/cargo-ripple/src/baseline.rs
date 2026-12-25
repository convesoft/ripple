//! Everything one published snapshot holds, as a value that collection builds and the store
//! publishes whole.

mod context;
mod current;
pub(crate) mod history;
mod identity;
mod settings;
pub mod store;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

pub use context::{Context, InputName, Mismatch, UnknownInput, Value};
pub use current::ContextError;
pub use history::Relation;
pub use identity::Identity;

use crate::build::ArtifactId;
use crate::collection::{AttemptCoverage, Coverage};
use crate::items::workspace::{Input, WorkspaceSnapshot};
use crate::items::{ItemHash, ItemId, SourcePath};
use crate::nextest::TestId;

/// The version of the database format. It covers this model and how the identity is computed.
pub const FORMAT_VERSION: u32 = 1;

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
    pub tests: BTreeMap<TestId, TestEvidence>,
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
    /// The same evidence gives the same identity on every machine.
    // @mara implements ADR-EVIDENCE-IDENTITY
    pub fn identity(&self) -> Identity {
        identity::of(self)
    }

    pub fn header(&self) -> Header {
        let mut gaps = BTreeMap::new();
        let mut programs = BTreeSet::new();
        for (test, evidence) in &self.tests {
            let (hits, lost) = match &evidence.coverage {
                TestCoverage::Complete(hits) => (Some(hits), None),
                TestCoverage::Incomplete { known, gaps } => (Some(known), Some(gaps)),
                TestCoverage::Missing { gaps } => (None, Some(gaps)),
            };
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
    /// Combine the attempts of one test. `snapshot` holds the sources that the build compiled.
    ///
    /// A retry can take another path through the code, so the hits of all attempts count. One
    /// attempt with lost hits makes the whole test incomplete.
    pub fn of(attempts: &[AttemptCoverage], snapshot: &WorkspaceSnapshot) -> Self {
        let mut known = Hits::default();
        let mut usable = false;
        let mut gaps = BTreeSet::new();
        for attempt in attempts {
            let coverage = match attempt {
                AttemptCoverage::Recorded(coverage) => coverage,
                AttemptCoverage::Incomplete { known, .. } => {
                    gaps.insert(Gap::LostHits);
                    known
                }
                AttemptCoverage::Missing => {
                    gaps.insert(Gap::NoProfile);
                    continue;
                }
                AttemptCoverage::Unusable(_) => {
                    gaps.insert(Gap::UnusableProfile);
                    continue;
                }
            };
            usable = true;
            if !coverage.unresolved.is_empty() {
                gaps.insert(Gap::UnresolvedSource);
            }
            if !known.add(coverage, snapshot) {
                gaps.insert(Gap::OutsideRoot);
            }
        }
        match (usable, Gaps::new(gaps)) {
            (true, None) => Self::Complete(known),
            (true, Some(gaps)) => Self::Incomplete { known, gaps },
            (false, Some(gaps)) => Self::Missing { gaps },
            // There was no attempt.
            (false, None) => Self::Missing {
                gaps: Gaps([Gap::NoProfile].into()),
            },
        }
    }
}

impl Hits {
    /// `false` if a compiled file with hits lies outside the root, which nothing here can record.
    fn add(&mut self, coverage: &Coverage, snapshot: &WorkspaceSnapshot) -> bool {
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
        let mut inside = true;
        for path in &coverage.unmapped {
            let relative = path.strip_prefix(&snapshot.root).ok();
            match relative.and_then(SourcePath::new) {
                Some(file) => drop(self.files.insert(file)),
                None => inside = false,
            }
        }
        inside
    }
}
