//! The files that the build scripts of the local packages read, as far as Cargo and rustc record
//! them.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use super::current::{places, relative};
use super::store::BaselineFiles;
use crate::items::workspace::{Outputs, WorkspaceSnapshot, links_to_directories};
use crate::items::{ItemHash, SourcePath};

/// A path is relative to the reported root. The root itself is the empty path.
// @mara implements ADR-CHANGE-EFFECTS
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct BuildScripts {
    /// By the directory of the package, as in [`LocalPackages`](crate::config::LocalPackages).
    pub packages: BTreeMap<PathBuf, ScriptInputs>,
    /// The content of each file that a script reads and that is no input of the workspace, such as
    /// one that Git ignores.
    pub unlisted: BTreeMap<SourcePath, ItemHash>,
}

/// What the build scripts of one package read. The paths are absolute in a
/// [`BuildOutput`](crate::build::BuildOutput).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ScriptInputs {
    /// What a script named with `rerun-if-changed`. A directory stands for every file below it.
    pub named: BTreeSet<PathBuf>,
    /// The sources of the scripts.
    pub modules: BTreeSet<PathBuf>,
    /// Whether a script named no path. Cargo then runs it again after any change in the package.
    pub names_nothing: bool,
}

const NAMED: &str = "named";
const MODULE: &str = "module";
const PACKAGE: &str = "package";

impl BuildScripts {
    /// Describe what the scripts of one build read, given the inputs of the workspace. What lies
    /// outside the root or was built is left out.
    // @mara implements ADR-COLLECTION-INPUTS
    pub(crate) fn of(
        built: &BTreeMap<PathBuf, ScriptInputs>,
        snapshot: &WorkspaceSnapshot,
        baseline: &BaselineFiles,
        outputs: &Outputs,
    ) -> Self {
        let root = &snapshot.root;
        let is_input = |path: &PathBuf| {
            let mut inputs = snapshot.inputs.keys();
            !outputs.contain(&root.join(path))
                || inputs.any(|input| input.as_path().starts_with(path))
        };
        let inside = |paths: &BTreeSet<PathBuf>| -> BTreeSet<PathBuf> {
            let places = paths.iter().flat_map(|path| places(root, path));
            places.filter(is_input).collect()
        };
        let packages = built.iter().map(|(directory, script)| {
            let mut named = inside(&script.named);
            // Cargo follows a link to a directory.
            let mut pending: Vec<_> = named.iter().cloned().collect();
            while let Some(path) = pending.pop() {
                let links = links_to_directories(&root.join(path), outputs);
                let targets = inside(&links).into_iter();
                pending.extend(targets.filter(|target| named.insert(target.clone())));
            }
            let script = ScriptInputs {
                named,
                modules: inside(&script.modules),
                names_nothing: script.names_nothing,
            };
            (relative(root, directory), script)
        });
        let mut scripts = Self {
            packages: packages.collect(),
            unlisted: BTreeMap::new(),
        };
        scripts.unlisted = scripts.read_unlisted(snapshot, baseline, outputs);
        scripts
    }

    /// The present content for [`Self::unlisted`].
    pub(crate) fn read_unlisted(
        &self,
        snapshot: &WorkspaceSnapshot,
        baseline: &BaselineFiles,
        outputs: &Outputs,
    ) -> BTreeMap<SourcePath, ItemHash> {
        let scripts = self.packages.values();
        let paths = scripts.flat_map(|script| script.named.iter().chain(&script.modules));
        snapshot.unlisted(paths.map(PathBuf::as_path), baseline, outputs)
    }

    /// Every fact in [`Self::packages`]: the package, its kind, and the path.
    pub(super) fn rows(&self) -> impl Iterator<Item = (&Path, &'static str, &Path)> {
        self.packages.iter().flat_map(|(package, script)| {
            let named = script.named.iter().map(|path| (NAMED, path.as_path()));
            let modules = script.modules.iter().map(|path| (MODULE, path.as_path()));
            let nothing = script.names_nothing.then_some((PACKAGE, Path::new("")));
            let rows = named.chain(modules).chain(nothing);
            rows.map(|(kind, path)| (package.as_path(), kind, path))
        })
    }

    /// Add what [`Self::rows`] gave. `None` for an unknown kind.
    pub(super) fn add_row(&mut self, package: PathBuf, kind: &str, path: PathBuf) -> Option<()> {
        let script = self.packages.entry(package).or_default();
        match kind {
            NAMED => drop(script.named.insert(path)),
            MODULE => drop(script.modules.insert(path)),
            PACKAGE => script.names_nothing = true,
            _ => return None,
        }
        Some(())
    }
}
