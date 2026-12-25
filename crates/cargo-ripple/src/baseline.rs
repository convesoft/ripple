//! Everything one published snapshot holds, as a value that collection builds and the store
//! publishes whole.

mod context;
mod identity;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

pub use context::{Context, InputName, Mismatch, UnknownInput, Value};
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

/// What a reader needs to identify a snapshot and check its compatibility.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Header {
    pub identity: Identity,
    pub path_base: PathBuf,
    pub context: Context,
    pub refresh: Refresh,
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
        reasons: Vec<String>,
    },
    /// No attempt left a usable profile.
    Missing {
        reasons: Vec<String>,
    },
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

impl Baseline {
    /// The same evidence gives the same identity on every machine.
    // @mara implements ADR-EVIDENCE-IDENTITY
    pub fn identity(&self) -> Identity {
        identity::of(self)
    }

    pub fn header(&self) -> Header {
        Header {
            identity: self.identity(),
            path_base: self.path_base.clone(),
            context: self.context.clone(),
            refresh: self.refresh.clone(),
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
        let mut reasons = Vec::new();
        if attempts.is_empty() {
            reasons.push("no attempt was recorded".to_owned());
        }
        for (index, attempt) in attempts.iter().enumerate() {
            let number = index + 1;
            match attempt {
                AttemptCoverage::Recorded(coverage) => {
                    usable = true;
                    known.add(coverage, snapshot);
                }
                AttemptCoverage::Incomplete {
                    known: part,
                    reason,
                } => {
                    usable = true;
                    known.add(part, snapshot);
                    reasons.push(format!("attempt {number}: {reason}"));
                }
                AttemptCoverage::Missing => {
                    reasons.push(format!("attempt {number} left no profile"));
                }
                AttemptCoverage::Unusable(reason) => {
                    reasons.push(format!("attempt {number}: {reason}"));
                }
            }
        }
        match (usable, reasons.is_empty()) {
            (true, true) => Self::Complete(known),
            (true, false) => Self::Incomplete { known, reasons },
            (false, _) => Self::Missing { reasons },
        }
    }
}

impl Hits {
    fn add(&mut self, coverage: &Coverage, snapshot: &WorkspaceSnapshot) {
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
        // A path outside the root belongs to the toolchain or a dependency. No input names it,
        // and the context covers both.
        let inside = coverage
            .unmapped
            .iter()
            .filter_map(|path| SourcePath::new(path.strip_prefix(&snapshot.root).ok()?));
        self.files.extend(inside);
    }
}
