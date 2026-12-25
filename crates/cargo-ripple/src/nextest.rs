//! Test identities shared by discovery and execution.

mod discovery;
mod options;
mod request;

pub use discovery::{DiscoveryError, Presence, TestBinary, TestPlan, TestSuite};

pub use request::{Nextest, NextestConfig};

pub(crate) use discovery::{Platforms, Protected};
pub(crate) use options::joined;
pub(crate) use request::{
    ConfigLayer, message, open_file, origin_base, origin_file, read_table, run,
};

use std::fmt;

use crate::PackageName;

// @mara enforces ADR-SHARED-IDENTITIES
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct TestBinaryId {
    pub package: PackageName,
    /// Preserve the nextest binary ID verbatim. Its format depends on the target kind.
    pub nextest_id: String,
}

/// All retry attempts for one case share this key.
// @mara enforces ADR-SHARED-IDENTITIES
// @mara implements REQ-TEST-SCOPE
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct TestId {
    pub binary: TestBinaryId,
    pub name: String,
}

/// The binary ID starts with the package name, so this names the whole identity.
impl fmt::Display for TestId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.binary.nextest_id, self.name)
    }
}
