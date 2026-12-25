//! An instrumented build kept apart from ordinary ones, and its runnable outputs.

mod config;
mod output;
#[doc(hidden)]
pub mod wrapper;

use std::path::PathBuf;

pub use config::{BuildConfig, BuildOptions};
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

/// The file produced for this artifact in one build.
// @mara implements ADR-SHARED-IDENTITIES
#[derive(Clone, Debug)]
pub struct BuildArtifact {
    pub id: ArtifactId,
    pub path: PathBuf,
}
