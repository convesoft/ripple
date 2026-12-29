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
    /// dependencies, and of those that replace a package.
    pub dependencies: BTreeSet<PathBuf>,
    /// Those of `dependencies` that it names as normal dependencies.
    pub normal: BTreeSet<PathBuf>,
    /// Those of `dependencies` that it names as build dependencies, if it has a build script.
    pub build: BTreeSet<PathBuf>,
    /// Whether Cargo uses it in place of another package, through `paths`, `[patch]`, or
    /// `[replace]`.
    pub replaces: bool,
    /// Whether it has a `proc-macro` target.
    pub proc_macro: bool,
    /// The source files of its build scripts and procedural macros, from the reported root. They
    /// can lie outside the directory of the package.
    pub compile_time: BTreeSet<PathBuf>,
}

impl LocalPackages {
    /// The directory of the package nearest above a path.
    // @mara implements ADR-CHANGE-EFFECTS
    pub fn directory_of(&self, path: &SourcePath) -> Option<&Path> {
        let mut above = path.as_path().ancestors().skip(1);
        above.find_map(|directory| Some(self.0.get_key_value(directory)?.0.as_path()))
    }

    /// The directories of the packages that can run code of this Rust file during compilation.
    // @mara implements ADR-CHANGE-EFFECTS
    pub fn compiling_with(&self, path: &SourcePath) -> impl Iterator<Item = &Path> {
        let nearest = self.directory_of(path);
        let packages = self.0.iter().filter(move |(directory, package)| {
            package.compile_time.contains(path.as_path())
                || package.proc_macro && nearest == Some(directory.as_path())
        });
        packages.map(|(directory, _)| directory.as_path())
    }

    /// The directories of the packages whose compilation can call this Rust file as part of a
    /// library: those with a build dependency that reaches the package nearest above the file, or
    /// one of those in `compiled`, through normal dependencies, and those with a procedural macro
    /// that does. `compiled` holds the directories of the packages known to compile the file.
    // @mara implements ADR-CHANGE-EFFECTS
    pub fn calling<'a>(
        &'a self,
        path: &SourcePath,
        compiled: &BTreeSet<&'a Path>,
    ) -> BTreeSet<&'a Path> {
        // Any other file can be data. An edit to one reaches all dependents of these packages.
        if path.as_path().extension() != Some("rs".as_ref()) {
            return BTreeSet::new();
        }
        let mut callers = BTreeSet::new();
        let mut reached = BTreeSet::new();
        let mut pending: Vec<_> = compiled.iter().copied().collect();
        pending.extend(self.directory_of(path));
        while let Some(library) = pending.pop() {
            if !reached.insert(library) {
                continue;
            }
            for (directory, package) in &self.0 {
                // A remote build script or procedural macro can call a replacement. Cargo does not
                // list remote packages here, so count every package that can depend on it.
                let is_caller = package.build.contains(library)
                    || directory == library && (package.proc_macro || package.replaces);
                if is_caller {
                    callers.insert(directory.as_path());
                }
                if package.normal.contains(library) {
                    pending.push(directory);
                }
            }
        }
        callers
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
