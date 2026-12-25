//! Test identities shared by discovery and execution.

mod discovery;

pub use discovery::{DiscoveryError, Nextest, Presence, TestBinary, TestPlan, TestSuite};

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
