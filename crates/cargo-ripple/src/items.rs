//! Source identities and the version of each item seen during one build.

use std::ops::Range;
use std::path::{Component, Path, PathBuf};

pub mod changes;
pub mod names;
pub mod rust;
pub mod workspace;

/// A file relative to the repository root, or the workspace root without Git.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct SourcePath(PathBuf);

impl SourcePath {
    /// Drop redundant separators and `.`. Reject absolute paths, `..`, and empty paths.
    /// This is a lexical check. It does not resolve symlinks.
    pub fn new(path: impl AsRef<Path>) -> Option<Self> {
        let mut relative = PathBuf::new();
        for component in path.as_ref().components() {
            match component {
                Component::Normal(name) => relative.push(name),
                Component::CurDir => {}
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
            }
        }
        (!relative.as_os_str().is_empty()).then_some(Self(relative))
    }

    pub fn as_path(&self) -> &Path {
        &self.0
    }
}

/// A lookup key. If several definitions share the key, retain every candidate.
// @mara enforces ADR-SHARED-IDENTITIES
// @mara implements ADR-ITEM-HASHES
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ItemId {
    pub source: SourcePath,
    /// Includes the module and, for methods, the enclosing implementation.
    pub qualified_name: String,
}

/// A nonempty digest of the normalized item content.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ItemHash(Box<[u8]>);

impl ItemHash {
    pub fn new(bytes: impl Into<Box<[u8]>>) -> Option<Self> {
        let bytes = bytes.into();
        (!bytes.is_empty()).then_some(Self(bytes))
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

/// An item as it appeared in the source used for one build.
#[derive(Clone, Debug)]
pub struct SourceItem {
    pub id: ItemId,
    pub hash: ItemHash,
    byte_range: Range<usize>,
}

impl SourceItem {
    /// Use zero-based byte offsets in the source file, with an exclusive end.
    pub fn new(id: ItemId, hash: ItemHash, byte_range: Range<usize>) -> Option<Self> {
        (!byte_range.is_empty()).then_some(Self {
            id,
            hash,
            byte_range,
        })
    }

    pub fn byte_range(&self) -> Range<usize> {
        self.byte_range.clone()
    }
}
