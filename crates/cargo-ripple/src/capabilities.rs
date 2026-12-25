//! What this build is and what it supports. It needs no workspace and no baseline.

use std::collections::BTreeMap;
use std::fmt;
use std::fs::File;
use std::io;

use serde::Serialize;

use crate::baseline::{self, Value};
use crate::collect::Collected;
use crate::config::CONFIGURATION_VERSION;
use crate::report::{
    Content, EXIT_STATUS_VERSION, Failure, FailureCode, PreviousBaseline, Report, Usage,
};
use crate::run::Ran;
use crate::select::Selected;
use crate::status::Status;

/// The commands of this build. A test of the binary compares them with its parser.
pub const OPERATIONS: &[&str] = &["capabilities", "collect", "run", "select", "status"];

/// Optional behavior that a caller can reach through one of the [`OPERATIONS`].
///
/// With `child-coverage`, `collect` also records what the child processes of a test ran.
pub const FEATURES: &[&str] = &["child-coverage"];

// @mara implements ADR-BUILD-IDENTIFIER
// @mara implements REQ-CAPABILITIES
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Capabilities {
    pub release: &'static str,
    /// Two different builds of one release differ here.
    pub build: String,
    pub operations: &'static [&'static str],
    pub features: &'static [&'static str],
    pub formats: Formats,
}

/// The version of every format that this build reads or writes.
// @mara implements REQ-FORMAT-VERSIONS
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Formats {
    /// The `ripple` table in the Cargo manifest.
    pub configuration: u64,
    pub database: u32,
    pub exit_status: u32,
    pub reports: BTreeMap<&'static str, u32>,
}

impl Content for Capabilities {
    const NAME: &'static str = "capabilities";
    const VERSION: u32 = 1;
}

/// Describe the running executable.
pub fn capabilities() -> Report<Capabilities> {
    match build_identifier() {
        Ok(build) => Report::success(Capabilities {
            release: env!("CARGO_PKG_VERSION"),
            build: build.to_string(),
            operations: OPERATIONS,
            features: FEATURES,
            formats: Formats {
                configuration: CONFIGURATION_VERSION,
                database: baseline::FORMAT_VERSION,
                exit_status: EXIT_STATUS_VERSION,
                reports: BTreeMap::from([
                    version_of::<Capabilities>(),
                    version_of::<Collected>(),
                    version_of::<Ran>(),
                    version_of::<Selected>(),
                    version_of::<Status>(),
                    version_of::<Usage>(),
                ]),
            },
        }),
        Err(error) => {
            let recovery = match error.kind() {
                io::ErrorKind::NotFound => "Make sure that /proc is mounted, then try again.",
                io::ErrorKind::PermissionDenied => {
                    "Give your user read permission for the cargo-ripple executable, then try again."
                }
                _ => "Reinstall cargo-ripple, then try again.",
            };
            let failure = Failure {
                code: FailureCode::Error,
                reason: format!("cannot read the running executable: {error}"),
                recovery: recovery.into(),
                previous_baseline: PreviousBaseline::Unverified,
            };
            Report::failed(failure, None)
        }
    }
}

fn version_of<C: Content>() -> (&'static str, u32) {
    (C::NAME, C::VERSION)
}

/// The SHA-256 of the running executable. The link leads to the file that this process started
/// from, even after another replaced it.
pub(crate) fn build_identifier() -> io::Result<Value> {
    Value::digest_from(File::open("/proc/self/exe")?)
}

impl fmt::Display for Capabilities {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let list = |names: &[&str]| match names {
            [] => "none".to_owned(),
            names => names.join(", "),
        };
        writeln!(f, "cargo-ripple {}", self.release)?;
        writeln!(f, "build: {}", self.build)?;
        writeln!(f, "operations: {}", list(self.operations))?;
        writeln!(f, "features: {}", list(self.features))?;
        write!(
            f,
            "formats: configuration {}, database {}, exit status {}",
            self.formats.configuration, self.formats.database, self.formats.exit_status
        )?;
        for (report, version) in &self.formats.reports {
            write!(f, ", {report} report {version}")?;
        }
        Ok(())
    }
}
