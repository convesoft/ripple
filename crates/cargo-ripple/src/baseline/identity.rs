//! One digest over the evidence of a snapshot, in an order that no machine changes.

use std::fmt;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use sha2::{Digest, Sha256};

use super::{Baseline, FORMAT_VERSION, Gap, Gaps, Hits, Revision, TestCoverage, Value};
use crate::build::ArtifactId;
use crate::items::rust::{Positions, Reach, RustSource};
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
        if text.len() != 64 {
            return None;
        }
        for (byte, [high, low]) in bytes.iter_mut().zip(text.as_bytes().as_chunks().0) {
            *byte = digit(*high)? << 4 | digit(*low)?;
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

    fn optional(&mut self, bytes: Option<&[u8]>) {
        self.number(usize::from(bytes.is_some()));
        self.bytes(bytes.unwrap_or_default());
    }

    fn gaps(&mut self, gaps: &Gaps) {
        let gaps = gaps.as_set();
        self.number(gaps.len());
        for gap in gaps {
            self.number(match gap {
                Gap::NoProfile => 0,
                Gap::UnusableProfile => 1,
                Gap::LostHits => 2,
                Gap::UnresolvedSource => 3,
                Gap::OutsideRoot => 4,
            });
        }
    }

    fn positions(&mut self, positions: &Positions) {
        self.optional(positions.explicit.as_deref());
        self.optional(positions.opaque.as_deref());
    }

    /// Everything that a comparison with a later version of the file reads.
    fn rust(&mut self, source: &RustSource) {
        self.bytes(source.content.as_bytes());
        let Ok(items) = &source.items else {
            // The parser's message explains the failure and decides nothing.
            return self.number(0);
        };
        self.number(1);
        self.bytes(items.outside.as_bytes());
        self.positions(&items.outside_positions);
        self.number(items.functions.len());
        for function in &items.functions {
            self.path(function.item.id.source.as_path());
            self.bytes(&function.item.id.qualified_name);
            self.bytes(function.item.hash.as_bytes());
            let range = function.item.byte_range();
            self.number(range.start);
            self.number(range.end);
            self.number(function.reach.len());
            for reach in &function.reach {
                self.number(match reach {
                    Reach::CompileTime => 0,
                    Reach::AttributeMacro => 1,
                    Reach::LocalDeclaration => 2,
                });
            }
            self.positions(&function.positions);
            self.number(usize::from(function.macro_scope.is_some()));
            self.number(function.macro_scope.unwrap_or_default());
            self.bytes(function.context.as_bytes());
            self.bytes(function.resolution.as_bytes());
        }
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
        match input {
            Input::Rust(source) => {
                encoder.number(0);
                encoder.rust(source);
            }
            Input::Other(content) => {
                encoder.number(1);
                encoder.bytes(content.as_bytes());
            }
        }
    }

    encoder.number(baseline.scripts.rows().count());
    for (package, kind, path) in baseline.scripts.rows() {
        encoder.path(package);
        encoder.bytes(kind);
        encoder.path(path);
    }
    encoder.number(baseline.scripts.unlisted.len());
    for (path, content) in &baseline.scripts.unlisted {
        encoder.path(path.as_path());
        encoder.bytes(content.as_bytes());
    }

    encoder.number(baseline.compiled.len());
    for (path, packages) in &baseline.compiled {
        encoder.path(path.as_path());
        encoder.number(packages.len());
        packages.iter().for_each(|package| encoder.path(package));
    }
    encoder.number(baseline.links.len());
    for (path, link) in &baseline.links {
        encoder.path(path.as_path());
        encoder.path(&link.target);
        encoder.number(link.leads_to_rust.into());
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
            TestCoverage::Incomplete { known, gaps } => {
                encoder.number(1);
                encoder.hits(known);
                encoder.gaps(gaps);
            }
            TestCoverage::Missing { gaps } => {
                encoder.number(2);
                encoder.gaps(gaps);
            }
        }
    }
    Identity(encoder.0.finalize().into())
}
