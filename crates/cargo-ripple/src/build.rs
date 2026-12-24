//! Runnable outputs of an instrumented build.

use std::path::PathBuf;

use crate::PackageName;
use crate::nextest::TestBinaryId;

/// A test harness and an executable can share the same Cargo target name.
// @mara enforces ADR-SHARED-IDENTITIES
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum ArtifactId {
    Test(TestBinaryId),
    Executable {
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
