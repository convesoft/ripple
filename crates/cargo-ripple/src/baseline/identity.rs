//! One digest over the evidence of a snapshot, in an order that no machine changes.

use std::fmt;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use sha2::{Digest, Sha256};

use super::{Baseline, FORMAT_VERSION, Hits, Revision, TestCoverage, Value};
use crate::build::ArtifactId;
use crate::items::workspace::Input;

/// Names the comparison point, coverage, context and observed programs of one snapshot.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Identity([u8; 32]);

impl Identity {
    /// Read the 64 lowercase hexadecimal digits that [`fmt::Display`] writes.
    pub fn from_hex(text: &str) -> Option<Self> {
        let digit = |byte: u8| match byte {
            b'0'..=b'9' => Some(byte - b'0'),
            b'a'..=b'f' => Some(byte - b'a' + 10),
            _ => None,
        };
        let mut bytes = [0; 32];
        let mut pairs = text.as_bytes().chunks_exact(2);
        if text.len() != 64 {
            return None;
        }
        for (byte, pair) in bytes.iter_mut().zip(&mut pairs) {
            *byte = digit(pair[0])? << 4 | digit(pair[1])?;
        }
        Some(Self(bytes))
    }
}

impl fmt::Display for Identity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

/// Every field has a length or a tag before it, so no two values share an encoding.
struct Encoder(Sha256);

impl Encoder {
    fn number(&mut self, number: usize) {
        self.0.update((number as u64).to_le_bytes());
    }

    fn bytes(&mut self, bytes: impl AsRef<[u8]>) {
        self.number(bytes.as_ref().len());
        self.0.update(bytes);
    }

    fn path(&mut self, path: &Path) {
        self.bytes(path.as_os_str().as_bytes());
    }

    fn revision(&mut self, revision: Option<&Revision>) {
        self.bytes(revision.map_or("", Revision::as_str));
    }

    fn reasons(&mut self, reasons: &[String]) {
        self.number(reasons.len());
        reasons.iter().for_each(|reason| self.bytes(reason));
    }

    fn hits(&mut self, hits: &Hits) {
        self.number(hits.items.len());
        for (id, hashes) in &hits.items {
            self.path(id.source.as_path());
            self.bytes(&id.qualified_name);
            self.number(hashes.len());
            hashes.iter().for_each(|hash| self.bytes(hash.as_bytes()));
        }
        self.number(hits.programs.len());
        for program in &hits.programs {
            let (kind, package, name) = match program {
                ArtifactId::Test(binary) => (0, &binary.package, &binary.nextest_id),
                ArtifactId::Executable { package, target } => (1, package, target),
                ArtifactId::Example { package, target } => (2, package, target),
            };
            self.number(kind);
            self.bytes(&package.0);
            self.bytes(name);
        }
        self.number(hits.files.len());
        hits.files.iter().for_each(|file| self.path(file.as_path()));
    }
}

pub(super) fn of(baseline: &Baseline) -> Identity {
    let mut encoder = Encoder(Sha256::new_with_prefix("ripple baseline"));
    encoder.number(FORMAT_VERSION as usize);
    encoder.path(&baseline.path_base);

    encoder.number(baseline.context.0.len());
    for (name, value) in &baseline.context.0 {
        encoder.bytes(name.to_string());
        match value {
            Value::Text(text) => {
                encoder.number(0);
                encoder.bytes(text);
            }
            Value::Digest(digest) => {
                encoder.number(1);
                encoder.bytes(digest);
            }
        }
    }

    encoder.revision(baseline.refresh.revision.as_ref());
    encoder.number(baseline.inputs.len());
    for (path, input) in &baseline.inputs {
        encoder.path(path.as_path());
        // The items of a Rust file follow from its content and the collector build.
        let (kind, content) = match input {
            Input::Rust(source) => (0, &source.content),
            Input::Other(content) => (1, content),
        };
        encoder.number(kind);
        encoder.bytes(content.as_bytes());
    }

    encoder.number(baseline.tests.len());
    for (test, evidence) in &baseline.tests {
        encoder.bytes(&test.binary.package.0);
        encoder.bytes(&test.binary.nextest_id);
        encoder.bytes(&test.name);
        encoder.revision(evidence.origin.as_ref());
        match &evidence.coverage {
            TestCoverage::Complete(hits) => {
                encoder.number(0);
                encoder.hits(hits);
            }
            TestCoverage::Incomplete { known, reasons } => {
                encoder.number(1);
                encoder.hits(known);
                encoder.reasons(reasons);
            }
            TestCoverage::Missing { reasons } => {
                encoder.number(2);
                encoder.reasons(reasons);
            }
        }
    }
    Identity(encoder.0.finalize().into())
}
