//! What this build is and what it supports. It needs no workspace and no baseline.

use std::collections::BTreeMap;
use std::fmt::{self, Write as _};
use std::fs::File;
use std::io::{self, Read};

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::baseline;
use crate::report::{
    Content, EXIT_STATUS_VERSION, Failure, FailureCode, PreviousBaseline, Report, Usage,
};

/// The commands of this build. A test of the binary compares them with its parser.
pub const OPERATIONS: &[&str] = &["capabilities"];

/// Optional behavior that a caller can reach through one of the [`OPERATIONS`].
///
/// `child-coverage` belongs here once `collect` exists.
pub const FEATURES: &[&str] = &[];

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
            build,
            operations: OPERATIONS,
            features: FEATURES,
            formats: Formats {
                database: baseline::FORMAT_VERSION,
                exit_status: EXIT_STATUS_VERSION,
                reports: BTreeMap::from([version_of::<Capabilities>(), version_of::<Usage>()]),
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

/// The link leads to the file that this process started from, even after another replaced it.
fn build_identifier() -> io::Result<String> {
    let mut executable = File::open("/proc/self/exe")?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 64 * 1024];
    loop {
        match executable.read(&mut buffer) {
            Ok(0) => break,
            Ok(length) => hasher.update(&buffer[..length]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    let mut identifier = String::from("sha256:");
    for byte in hasher.finalize() {
        let _ = write!(identifier, "{byte:02x}");
    }
    Ok(identifier)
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
            "formats: database {}, exit status {}",
            self.formats.database, self.formats.exit_status
        )?;
        for (report, version) in &self.formats.reports {
            write!(f, ", {report} report {version}")?;
        }
        Ok(())
    }
}
