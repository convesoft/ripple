//! The packages whose sources are local, and which of them depend on each other.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::PackageName;
use crate::items::SourcePath;

/// Every local package, by its directory relative to the reported root. The root itself is the
/// empty path. A directory outside the root starts with `..`, so it holds no changed path, but
/// its package can still connect two others.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct LocalPackages(pub BTreeMap<PathBuf, LocalPackage>);

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LocalPackage {
    pub name: PackageName,
    /// The directories of the local packages that this one names as normal, development, or build
    /// dependencies.
    pub dependencies: BTreeSet<PathBuf>,
}

impl LocalPackages {
    /// The directory of the package nearest above a path.
    // @mara implements ADR-CHANGE-EFFECTS
    pub fn directory_of(&self, path: &SourcePath) -> Option<&Path> {
        let mut above = path.as_path().ancestors().skip(1);
        above.find_map(|directory| Some(self.0.get_key_value(directory)?.0.as_path()))
    }

    /// The package in `directory` and every package that depends on it, directly or not.
    // @mara implements ADR-CHANGE-EFFECTS
    pub fn with_dependents(&self, directory: &Path) -> BTreeSet<&PackageName> {
        let mut found = BTreeSet::new();
        let mut pending: Vec<_> = self.0.get_key_value(directory).into_iter().collect();
        while let Some((directory, package)) = pending.pop() {
            // Development dependencies can form a cycle.
            if found.insert((directory, &package.name)) {
                let dependents = self.0.iter();
                pending.extend(
                    dependents.filter(|(_, package)| package.dependencies.contains(directory)),
                );
            }
        }
        found.into_iter().map(|(_, name)| name).collect()
    }
}
