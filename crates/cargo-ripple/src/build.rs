//! An instrumented build kept apart from ordinary ones, and its runnable outputs.

mod config;
mod directory;
mod output;
#[doc(hidden)]
pub mod wrapper;

use std::path::PathBuf;

pub use config::{BuildConfig, BuildOptions};
pub(crate) use directory::{Request, claim, require_usual_place};
pub use output::BuildOutput;

use crate::PackageName;
use crate::nextest::TestBinaryId;

/// A test harness, an executable and an example can share the same Cargo target name.
// @mara enforces ADR-SHARED-IDENTITIES
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum ArtifactId {
    Test(TestBinaryId),
    Executable {
        package: PackageName,
        target: String,
    },
    Example {
        package: PackageName,
        target: String,
    },
}

impl ArtifactId {
    /// The kind, package and name. Their text is stable, since the database and the reports use it.
    pub(crate) fn parts(&self) -> (&'static str, &PackageName, &str) {
        match self {
            Self::Test(binary) => ("test", &binary.package, &binary.nextest_id),
            Self::Executable { package, target } => ("executable", package, target),
            Self::Example { package, target } => ("example", package, target),
        }
    }
}

/// The file produced for this artifact in one build.
// @mara implements ADR-SHARED-IDENTITIES
#[derive(Clone, Debug)]
pub struct BuildArtifact {
    pub id: ArtifactId,
    pub path: PathBuf,
}
