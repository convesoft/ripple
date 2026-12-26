//! The files that the build scripts of the local packages read, as far as Cargo and rustc record
//! them.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

use super::current::relative;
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
    /// one that Git ignores. A directory that a script names has an entry too, so that its absence
    /// differs.
    pub unlisted: BTreeMap<SourcePath, ItemHash>,
}

/// What the build scripts of one package read. The paths are absolute in a
/// [`BuildOutput`](crate::build::BuildOutput).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ScriptInputs {
    /// What a script named with `rerun-if-changed`. A directory stands for every file below it.
    ///
    /// In a baseline, this set and the next two also hold every link on the way to a path. A root
    /// that a script names is only in `roots`.
    pub named: BTreeSet<PathBuf>,
    /// The crate roots of the scripts.
    pub roots: BTreeSet<PathBuf>,
    /// What else the compiler read for the scripts. It lists the text of `include_str!` in the same
    /// way as a module.
    pub modules: BTreeSet<PathBuf>,
    /// Whether a script named no path. Cargo then runs it again after any change in the package.
    pub names_nothing: bool,
}

const NAMED: &str = "named";
const ROOT: &str = "root";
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
        let inside = |path: &PathBuf| {
            let path = path.strip_prefix(root).ok()?.to_path_buf();
            is_input(&path).then_some(path)
        };
        let compiled = |paths: &BTreeSet<PathBuf>| -> BTreeSet<PathBuf> {
            let places = paths.iter().flat_map(|path| {
                let (links, end) = follow(path);
                links.into_iter().chain([end])
            });
            places.filter_map(|place| inside(&place)).collect()
        };
        let packages = built.iter().map(|(directory, script)| {
            let roots = compiled(&script.roots);
            let mut named = BTreeSet::new();
            let mut pending: Vec<_> = script.named.iter().cloned().collect();
            while let Some(path) = pending.pop() {
                let (links, end) = follow(&path);
                named.extend(links.iter().filter_map(inside));
                // Cargo follows a link to a directory.
                if inside(&end).is_some_and(|place| named.insert(place)) {
                    pending.extend(links_to_directories(&end, outputs));
                }
            }
            // Scripts name their own source to limit when Cargo runs them again, not to read it.
            named.retain(|path| !roots.contains(path));
            let script = ScriptInputs {
                named,
                modules: compiled(&script.modules),
                roots,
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
        let paths = scripts.flat_map(|script| {
            let compiled = script.roots.iter().chain(&script.modules);
            script.named.iter().chain(compiled)
        });
        snapshot.unlisted(paths.map(PathBuf::as_path), baseline, outputs)
    }

    /// Every fact in [`Self::packages`]: the package, its kind, and the path.
    pub(super) fn rows(&self) -> impl Iterator<Item = (&Path, &'static str, &Path)> {
        self.packages.iter().flat_map(|(package, script)| {
            let named = script.named.iter().map(|path| (NAMED, path.as_path()));
            let roots = script.roots.iter().map(|path| (ROOT, path.as_path()));
            let modules = script.modules.iter().map(|path| (MODULE, path.as_path()));
            let nothing = script.names_nothing.then_some((PACKAGE, Path::new("")));
            let rows = named.chain(roots).chain(modules).chain(nothing);
            rows.map(|(kind, path)| (package.as_path(), kind, path))
        })
    }

    /// Add what [`Self::rows`] gave. `None` for an unknown kind.
    pub(super) fn add_row(&mut self, package: PathBuf, kind: &str, path: PathBuf) -> Option<()> {
        let script = self.packages.entry(package).or_default();
        match kind {
            NAMED => drop(script.named.insert(path)),
            ROOT => drop(script.roots.insert(path)),
            MODULE => drop(script.modules.insert(path)),
            PACKAGE => script.names_nothing = true,
            _ => return None,
        }
        Some(())
    }
}

/// Every symbolic link on the way from an absolute path to what it names, each by its real place,
/// and the real place of what it names. Nothing need exist there.
// @mara implements ADR-COLLECTION-INPUTS
fn follow(path: &Path) -> (BTreeSet<PathBuf>, PathBuf) {
    /// Linux gives up here too, so a loop ends.
    const MOST_LINKS: usize = 40;
    let parts = |path: &Path| -> Vec<OsString> {
        let parts = path.components().rev();
        parts.map(|part| part.as_os_str().to_owned()).collect()
    };
    let (mut links, mut followed) = (BTreeSet::new(), 0);
    let mut place = PathBuf::new();
    let mut pending = parts(path);
    while let Some(part) = pending.pop() {
        if part == Component::ParentDir.as_os_str() {
            place.pop();
        } else if part != Component::CurDir.as_os_str() {
            place.push(part);
            let target = std::fs::read_link(&place).ok();
            if let Some(target) = target.filter(|_| followed < MOST_LINKS) {
                followed += 1;
                links.insert(place.clone());
                place.pop();
                pending.extend(parts(&target));
            }
        }
    }
    (links, place)
}
