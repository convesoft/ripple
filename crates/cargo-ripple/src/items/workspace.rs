//! The files that supply a build, listed with Git when the workspace has it.
//!
//! Both listings cover the whole root, follow `.gitignore`, and leave out cache directories such
//! as `target/`. An ignored file counts only if Git tracks it or an earlier snapshot has it. The
//! files of the baseline in use never count. Neither do untracked files in the output directories of
//! the request, whether or not those are marked as caches, unless [`Outputs`] knows them as sources.
//!
//! Opening a pipe waits for a writer. An ignore file that is a pipe is never opened and supplies
//! no rules, so the listing can only grow.

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::ffi::OsStr;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, ErrorKind, Read};
use std::ops::Bound;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

use ignore::gitignore::Gitignore;
use sha2::{Digest, Sha256};

use super::changes::SourceChanges;
use super::names::WorkspaceNames;
use super::rust::RustSource;
use super::{ItemHash, SourcePath};
use crate::baseline::store::BaselineFiles;
use crate::process;

/// Every input below one root, read from the working tree.
#[derive(Clone, Debug)]
pub struct WorkspaceSnapshot {
    /// The repository root in Git, and the Cargo workspace root otherwise. Absolute and local.
    pub root: PathBuf,
    /// The Cargo workspace relative to `root`. Empty when they are the same directory.
    /// Two snapshots share a path base when these match.
    pub workspace: PathBuf,
    pub inputs: BTreeMap<SourcePath, Input>,
    /// The listed paths that [`WorkspaceSnapshot::capture`] left out as files of the baseline. An
    /// earlier snapshot can hold one as an input.
    pub baseline_files: BTreeSet<SourcePath>,
}

/// The directories that hold the build outputs of a request, and the sources known to lie there. A
/// target directory can be any directory, so its place alone does not make a file an output.
#[derive(Clone, Debug)]
pub(crate) struct Outputs {
    directories: Vec<PathBuf>,
    sources: BTreeSet<PathBuf>,
}

impl Outputs {
    /// Take the directories from [`Workspace::output_directories`](crate::config::Workspace).
    pub fn of(directories: &[PathBuf]) -> Self {
        Self {
            directories: directories.into(),
            sources: BTreeSet::new(),
        }
    }

    /// Treat these files like any other file, so that only an ignore rule or a cache mark leaves
    /// them out.
    // @mara implements REQ-WORKSPACE-CHANGES
    pub fn keep(&mut self, files: impl IntoIterator<Item = PathBuf>) {
        let files = files.into_iter().filter(|file| self.contain(file));
        let added: Vec<_> = files.collect();
        self.sources.extend(added);
    }

    /// Whether the path lies below one of the directories, and neither is a known source nor holds
    /// one. A link in place of a directory is an input itself.
    pub fn contain(&self, path: &Path) -> bool {
        let inside = |directory: &PathBuf| path != directory && path.starts_with(directory);
        // Paths sort by component, so what lies below a path directly follows it.
        let bounds = (Bound::Included(path), Bound::Unbounded);
        let next = || self.sources.range::<Path, _>(bounds).next();
        self.directories.iter().any(inside) && !next().is_some_and(|next| next.starts_with(path))
    }
}

/// The directory that every reported path starts from, found without reading the inputs.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PathBase {
    /// See [`WorkspaceSnapshot::root`].
    pub root: PathBuf,
    /// See [`WorkspaceSnapshot::workspace`].
    pub workspace: PathBuf,
    /// Whether `root` is a Git checkout that holds the workspace.
    pub git: bool,
}

#[derive(Clone, Debug)]
pub enum Input {
    /// A file with the extension `rs`.
    Rust(RustSource),
    /// A digest of any other file, its executable bit included. For a symbolic link that leads to
    /// no regular file, a digest of the link.
    Other(ItemHash),
}

/// A rename appears as one removed and one added path.
#[derive(Clone, Debug)]
pub enum InputChange {
    Added(Option<SourceChanges>),
    Removed(Option<SourceChanges>),
    /// The Rust changes are empty when only comments or formatting differ.
    Modified(Option<SourceChanges>),
}

#[derive(Debug)]
pub enum SnapshotError {
    Io { path: PathBuf, source: io::Error },
    Git { directory: PathBuf, message: String },
}

/// The two snapshots name their paths from different directories.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PathBaseMismatch {
    pub before: PathBuf,
    pub after: PathBuf,
}

impl WorkspaceSnapshot {
    /// Read the inputs of the Cargo workspace at `workspace`. Pass the snapshot to compare with
    /// as `known`. Its paths stay inputs even if this listing would leave them out. Only the paths
    /// of `baseline`, the one in use, are never inputs. No link is followed to find them.
    ///
    /// Take `outputs` from [`Workspace::output_directories`](crate::config::Workspace).
    // @mara implements ADR-OPTIONAL-GIT
    // @mara implements REQ-WORKSPACE-CHANGES
    pub fn capture(
        workspace: &Path,
        known: Option<&Self>,
        baseline: Option<&BaselineFiles>,
        outputs: &[PathBuf],
    ) -> Result<Self, SnapshotError> {
        Self::capture_with(workspace, known, baseline, &Outputs::of(outputs))
    }

    /// As [`Self::capture`], with the sources that are known to lie in the output directories.
    pub(crate) fn capture_with(
        workspace: &Path,
        known: Option<&Self>,
        baseline: Option<&BaselineFiles>,
        outputs: &Outputs,
    ) -> Result<Self, SnapshotError> {
        let workspace = canonical_workspace(workspace)?;
        let (root, mut files) = match git_listing(&workspace, outputs)? {
            Some(listing) => listing,
            None => (workspace.clone(), walk(&workspace, outputs)?),
        };
        let relative = workspace.strip_prefix(&root).unwrap_or(Path::new(""));
        if let Some(known) = known.filter(|known| known.workspace == relative) {
            files.extend(known.inputs.keys().map(|path| root.join(path.as_path())));
        }

        let (mut inputs, mut baseline_files) = (BTreeMap::new(), BTreeSet::new());
        let mut sources = Vec::new();
        for file in files {
            let Some(path) = file.strip_prefix(&root).ok().and_then(SourcePath::new) else {
                continue;
            };
            if baseline.is_some_and(|baseline| baseline.contains(&file)) {
                baseline_files.insert(path);
            } else if let Some((kind, bytes)) = Input::content(&file)? {
                if kind != b'l' && file.extension() == Some(OsStr::new("rs")) {
                    sources.push((path, bytes));
                } else {
                    inputs.insert(path, Input::Other(Input::digest(kind, &bytes)));
                }
            }
        }
        // What a file can observe depends on names that other files define.
        let names = WorkspaceNames::of(sources.iter().map(|(_, bytes)| bytes.as_slice()));
        inputs.extend(sources.into_iter().map(|(path, bytes)| {
            let source = RustSource::parse_in(path.clone(), &bytes, &names);
            (path, Input::Rust(source))
        }));
        Ok(Self {
            workspace: relative.to_path_buf(),
            root,
            inputs,
            baseline_files,
        })
    }

    /// Whether the absolute path is an input.
    pub(crate) fn holds(&self, path: &Path) -> bool {
        let path = path.strip_prefix(&self.root).ok().and_then(SourcePath::new);
        path.is_some_and(|path| self.inputs.contains_key(&path))
    }

    /// Digest each file at or below these paths that is no input. A path is relative to the root,
    /// and no link to a directory is followed. A file that cannot be read counts as absent, since
    /// the build could not read it either. If a path itself is a directory, it gets a digest that
    /// no file has.
    // @mara implements ADR-COLLECTION-INPUTS
    pub(crate) fn unlisted<'a>(
        &self,
        paths: impl Iterator<Item = &'a Path>,
        baseline: &BaselineFiles,
        outputs: &Outputs,
    ) -> BTreeMap<SourcePath, ItemHash> {
        let (mut files, mut directories) = (BTreeSet::new(), Vec::new());
        for path in paths {
            let place = self.root.join(path);
            if is_directory(&place) {
                directories.extend(SourcePath::new(path));
            }
            files_below(place, outputs, &mut files);
        }
        let directories = directories.into_iter();
        let directories = directories.map(|path| (path, Input::digest(b'd', &[])));
        let files = files.into_iter().filter_map(|file| {
            let path = SourcePath::new(file.strip_prefix(&self.root).ok()?)?;
            if self.inputs.contains_key(&path) || baseline.contains(&file) {
                return None;
            }
            let (kind, bytes) = Input::content(&file).ok()??;
            Some((path, Input::digest(kind, &bytes)))
        });
        files.chain(directories).collect()
    }

    /// List every input that differs in `after`, except those that `after` recognized as files of
    /// the baseline. For this, `after` must have been captured with `self` as `known`.
    // @mara implements REQ-WORKSPACE-CHANGES
    // @mara implements REQ-PATH-BASE
    pub fn changes_to(
        &self,
        after: &Self,
    ) -> Result<BTreeMap<SourcePath, InputChange>, PathBaseMismatch> {
        if self.workspace != after.workspace {
            return Err(PathBaseMismatch {
                before: self.workspace.clone(),
                after: after.workspace.clone(),
            });
        }
        let paths: BTreeSet<_> = self.inputs.keys().chain(after.inputs.keys()).collect();
        Ok(paths
            .into_iter()
            .filter(|path| !after.baseline_files.contains(*path))
            .filter_map(|path| {
                let change = InputChange::between(self.inputs.get(path), after.inputs.get(path))?;
                Some((path.clone(), change))
            })
            .collect())
    }
}

impl PathBase {
    /// The path base that [`WorkspaceSnapshot::capture`] gives the same workspace.
    // @mara implements REQ-PATH-BASE
    pub fn of(workspace: &Path) -> Result<Self, SnapshotError> {
        let workspace = canonical_workspace(workspace)?;
        // Every listing holds the tracked files, so a tracked manifest needs no full one.
        let tracked = in_repository(&workspace)
            && !git(&workspace, &["ls-files", "--cached", "--", "Cargo.toml"])?.is_empty();
        let root = if tracked {
            Some(git_root(&workspace)?)
        } else {
            // No output directory holds the manifest.
            git_listing(&workspace, &Outputs::of(&[]))?.map(|(root, _)| root)
        };
        let git = root.is_some();
        let root = root.unwrap_or_else(|| workspace.clone());
        Ok(Self {
            workspace: workspace
                .strip_prefix(&root)
                .unwrap_or(Path::new(""))
                .into(),
            root,
            git,
        })
    }
}

fn canonical_workspace(workspace: &Path) -> Result<PathBuf, SnapshotError> {
    let workspace = fs::canonicalize(workspace).map_err(io_error(workspace))?;
    let manifest = workspace.join("Cargo.toml");
    fs::metadata(&manifest).map_err(io_error(&manifest))?;
    Ok(workspace)
}

fn in_repository(workspace: &Path) -> bool {
    workspace
        .ancestors()
        .any(|directory| directory.join(".git").exists())
}

/// The checkout that holds a canonical workspace, with its files. `None` without one.
fn git_listing(
    workspace: &Path,
    outputs: &Outputs,
) -> Result<Option<(PathBuf, BTreeSet<PathBuf>)>, SnapshotError> {
    if !in_repository(workspace) {
        return Ok(None);
    }
    let root = git_root(workspace)?;
    let files = git_files(&root, outputs)?.all;
    // An unpacked archive can sit in an ignored directory of an unrelated repository.
    let holds_workspace = files.contains(&workspace.join("Cargo.toml"));
    Ok(holds_workspace.then_some((root, files)))
}

impl Input {
    /// The bytes behind a path and their kind: `l` for the target of a link that leads to no
    /// regular file, `x` for an executable file, and `f` for any other file. `None` when no file or
    /// link exists there.
    fn content(file: &Path) -> Result<Option<(u8, Vec<u8>)>, SnapshotError> {
        let absent = |error: &io::Error| {
            matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
        };
        let link = match fs::symlink_metadata(file) {
            Ok(metadata) => metadata.is_symlink(),
            Err(error) if absent(&error) => return Ok(None),
            Err(error) => return Err(io_error(file)(error)),
        };
        // Follow a link, since rustc names a linked source by the path of the link.
        let metadata = match fs::metadata(file) {
            Ok(metadata) if metadata.is_file() => metadata,
            Ok(_) | Err(_) if link => {
                let target = fs::read_link(file).map_err(io_error(file))?;
                return Ok(Some((b'l', target.into_os_string().into_vec())));
            }
            Ok(_) => return Ok(None),
            Err(error) if absent(&error) => return Ok(None),
            Err(error) => return Err(io_error(file)(error)),
        };
        let bytes = match fs::read(file) {
            Ok(bytes) => bytes,
            Err(error) if absent(&error) => return Ok(None),
            Err(error) => return Err(io_error(file)(error)),
        };
        let executable = metadata.permissions().mode() & 0o111 != 0;
        Ok(Some((if executable { b'x' } else { b'f' }, bytes)))
    }

    fn digest(kind: u8, bytes: &[u8]) -> ItemHash {
        let hash = Sha256::new_with_prefix([kind]).chain_update(bytes);
        ItemHash(hash.finalize().to_vec().into())
    }

    fn rust(&self) -> Option<&RustSource> {
        match self {
            Self::Rust(source) => Some(source),
            Self::Other(_) => None,
        }
    }
}

impl InputChange {
    /// `None` if both sides hold the same content.
    pub(crate) fn between(before: Option<&Input>, after: Option<&Input>) -> Option<Self> {
        let same = match (before, after) {
            (Some(Input::Rust(before)), Some(Input::Rust(after))) => {
                before.content == after.content
            }
            (Some(Input::Other(before)), Some(Input::Other(after))) => before == after,
            _ => false,
        };
        if same {
            return None;
        }
        let sources = (before.and_then(Input::rust), after.and_then(Input::rust));
        let rust = (sources.0.is_some() || sources.1.is_some())
            .then(|| SourceChanges::between(sources.0, sources.1));
        Some(match (before, after) {
            (None, _) => Self::Added(rust),
            (_, None) => Self::Removed(rust),
            _ => Self::Modified(rust),
        })
    }
}

/// List files and links without Git, so that a copied tree yields the paths of its checkout.
fn walk(root: &Path, outputs: &Outputs) -> Result<BTreeSet<PathBuf>, SnapshotError> {
    let mut files = BTreeSet::new();
    walk_directory(root, outputs, &mut Vec::new(), &mut files)?;
    Ok(files)
}

/// `rules` holds the ignore rules of the parent directories, outermost first.
fn walk_directory(
    directory: &Path,
    outputs: &Outputs,
    rules: &mut Vec<Gitignore>,
    files: &mut BTreeSet<PathBuf>,
) -> Result<(), SnapshotError> {
    let failure = || io_error(directory);
    let source = directory.join(".gitignore");
    // Like Git, follow no link here.
    let readable = fs::symlink_metadata(&source).is_ok_and(|metadata| metadata.is_file());
    if readable {
        // As in Git, a line that does not parse leaves the other rules in force.
        rules.push(Gitignore::new(source).0);
    }
    for entry in fs::read_dir(directory).map_err(failure())? {
        let entry = entry.map_err(failure())?;
        let path = entry.path();
        let is_directory = entry.file_type().map_err(io_error(&path))?.is_dir();
        // The innermost rule that matches decides.
        let ignored = rules
            .iter()
            .rev()
            .map(|rules| rules.matched(&path, is_directory))
            .find(|matched| !matched.is_none())
            .is_some_and(|matched| matched.is_ignore());
        if ignored || entry.file_name() == ".git" || outputs.contain(&path) {
            continue;
        }
        if !is_directory {
            files.insert(path);
        } else if !is_cache(&path) {
            walk_directory(&path, outputs, rules, files)?;
        }
    }
    if readable {
        rules.pop();
    }
    Ok(())
}

/// Add the file at `path`, or every file and link below it if it is a directory. As in the listings,
/// skip caches, outputs, and what Git keeps, but only below `path`. Skip what cannot be read.
fn files_below(path: PathBuf, outputs: &Outputs, files: &mut BTreeSet<PathBuf>) {
    if !is_directory(&path) {
        files.insert(path);
        return;
    }
    for entry in fs::read_dir(&path).into_iter().flatten().flatten() {
        let path = entry.path();
        if entry.file_name() != ".git" && !outputs.contain(&path) && !is_cache(&path) {
            files_below(path, outputs, files);
        }
    }
}

/// A link to a directory is none.
fn is_directory(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_dir())
}

/// Every link at or below `path` that leads to a directory.
pub(crate) fn links_to_directories(path: &Path, outputs: &Outputs) -> BTreeSet<PathBuf> {
    let mut files = BTreeSet::new();
    files_below(path.into(), outputs, &mut files);
    // A directory among them can only be the target of a link.
    files.retain(|file| file.is_dir());
    files
}

/// Every path below the root of a Git checkout whose content is not that of the current commit.
/// This covers the inputs that Git does not track and the submodules. It names no ignored file and
/// no untracked one in `outputs`.
// @mara implements REQ-FULL-COLLECTION
pub(crate) fn uncommitted(
    root: &Path,
    outputs: &Outputs,
) -> Result<BTreeSet<PathBuf>, SnapshotError> {
    let untracked = git_files(root, outputs)?.untracked;
    let relative = untracked
        .iter()
        .filter_map(|path| path.strip_prefix(root).ok());
    let mut paths: BTreeSet<_> = relative.map(Path::to_path_buf).collect();
    // The listing above names the untracked files, also those in submodules. So Git need not open
    // an ignore file here.
    let arguments = [
        "--no-optional-locks",
        "status",
        "--porcelain=v1",
        "-z",
        "--no-renames",
        "--untracked-files=no",
        "--ignore-submodules=untracked",
    ];
    let status = git(root, &arguments)?;
    let entries = status.split(|byte| *byte == 0);
    // Two letters and a space come before each path.
    let changed = entries.filter_map(|entry| entry.get(3..));
    paths.extend(changed.map(|path| PathBuf::from(OsStr::from_bytes(path))));
    Ok(paths)
}

#[derive(Default)]
struct GitFiles {
    all: BTreeSet<PathBuf>,
    /// The files that no index names.
    untracked: BTreeSet<PathBuf>,
}

/// `root` must be the canonical top level of a checkout.
fn git_files(root: &Path, outputs: &Outputs) -> Result<GitFiles, SnapshotError> {
    let mut files = GitFiles::default();
    let mut list = |arguments: &[&str], untracked: bool, walked: Option<&BTreeSet<PathBuf>>| {
        let output = git(root, arguments)?;
        for name in output
            .split(|byte| *byte == 0)
            .filter(|name| !name.is_empty())
        {
            let path = root.join(OsStr::from_bytes(name));
            let cached = || {
                path.ancestors()
                    .skip(1)
                    .take_while(|directory| *directory != root)
                    .any(is_cache)
            };
            if untracked && (outputs.contain(&path) || cached()) {
                continue;
            }
            // Git lists a submodule or an embedded repository as one directory.
            match fs::symlink_metadata(&path) {
                Ok(metadata) if metadata.is_dir() => {
                    // Its own index names the ignored files that it tracks. `root` is canonical,
                    // so a repository found at exactly `path` lies strictly below it. A link back
                    // to a parent fails this test, which bounds the recursion.
                    let nested = path.join(".git").exists() && git_root(&path)? == path;
                    let mut inner = GitFiles::default();
                    if nested {
                        inner = git_files(&path, outputs)?;
                    } else {
                        inner.all = walk(&path, outputs)?;
                    }
                    files.untracked.extend(if nested && !untracked {
                        inner.untracked
                    } else {
                        inner.all.clone()
                    });
                    files.all.extend(inner.all);
                }
                _ if walked.is_none_or(|walked| walked.contains(&path)) => {
                    if untracked {
                        files.untracked.insert(path.clone());
                    }
                    files.all.insert(path);
                }
                _ => {}
            }
        }
        Ok(())
    };
    list(&["ls-files", "-z", "--cached"], false, None)?;
    if git_reads_a_pipe(root) {
        // Without `--exclude-standard`, Git reads no ignore file. The walk applies the usable ones.
        let walked = walk(root, outputs)?;
        list(&["ls-files", "-z", "--others"], true, Some(&walked))?;
    } else {
        list(
            &["ls-files", "-z", "--others", "--exclude-standard"],
            true,
            None,
        )?;
    }
    Ok(files)
}

/// Whether listing the untracked files of a checkout could open a pipe as an ignore file.
fn git_reads_a_pipe(root: &Path) -> bool {
    let line = |arguments: &[&str]| {
        let output = git(root, arguments).ok()?;
        let path = output.strip_suffix(b"\n").unwrap_or(&output);
        Some(root.join(OsStr::from_bytes(path)))
    };
    let shared = line(&["rev-parse", "--git-path", "info/exclude"]);
    let personal = line(&["config", "--type=path", "--get", "core.excludesFile"])
        .or_else(default_excludes_file);
    shared.is_some_and(|path| is_pipe(&path))
        || personal.is_some_and(|path| is_pipe(&path))
        || has_ignore_pipe(root)
}

/// Where Git looks when `core.excludesFile` is not set.
fn default_excludes_file() -> Option<PathBuf> {
    let directory = |name| env::var_os(name).filter(|value| !value.is_empty());
    let configuration = directory("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(directory("HOME")?).join(".config")))?;
    Some(configuration.join("git/ignore"))
}

/// Search every directory, ignored ones included, since only Git knows which of them it enters.
/// Git skips a directory that it cannot read, so this does too.
fn has_ignore_pipe(directory: &Path) -> bool {
    let entries = fs::read_dir(directory).into_iter().flatten().flatten();
    entries.into_iter().any(|entry| {
        let (name, kind) = (entry.file_name(), entry.file_type());
        if kind.is_ok_and(|kind| kind.is_dir()) {
            name != ".git" && has_ignore_pipe(&entry.path())
        } else {
            name == ".gitignore" && is_pipe(&entry.path())
        }
    })
}

fn is_pipe(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|metadata| metadata.file_type().is_fifo())
}

fn git_root(directory: &Path) -> Result<PathBuf, SnapshotError> {
    let output = git(directory, &["rev-parse", "--show-toplevel"])?;
    let path = output.strip_suffix(b"\n").unwrap_or(&output);
    let path = Path::new(OsStr::from_bytes(path));
    fs::canonicalize(path).map_err(io_error(path))
}

pub(crate) fn git(directory: &Path, arguments: &[&str]) -> Result<Vec<u8>, SnapshotError> {
    let failure = |message: String| SnapshotError::Git {
        directory: directory.to_path_buf(),
        message,
    };
    let mut command = Command::new("git");
    command.arg("-C").arg(directory).args(arguments);
    // A Git hook exports these for its own repository.
    for name in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_COMMON_DIR",
        "GIT_PREFIX",
    ] {
        command.env_remove(name);
    }
    // A partial clone would otherwise fetch an object that it lacks.
    command.env("GIT_NO_LAZY_FETCH", "1");
    let output = process::output(&mut command).map_err(|error| failure(error.to_string()))?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(failure(
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        ))
    }
}

/// Cargo marks its target directories with the [cache directory tag](https://bford.info/cachedir/).
fn is_cache(directory: &Path) -> bool {
    const SIGNATURE: &[u8] = b"Signature: 8a477f597d28d172789f06886806bc55";
    let mut start = [0; SIGNATURE.len()];
    let marker = directory.join("CACHEDIR.TAG");
    // The format requires a regular file. Opening a pipe would wait for a writer.
    fs::symlink_metadata(&marker).is_ok_and(|metadata| metadata.is_file())
        && File::open(marker)
            .and_then(|mut file| file.read_exact(&mut start))
            .is_ok_and(|()| start == SIGNATURE)
}

fn io_error(path: &Path) -> impl FnOnce(io::Error) -> SnapshotError {
    let path = path.to_path_buf();
    move |source| SnapshotError::Io { path, source }
}

impl fmt::Display for SnapshotError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, source } => {
                write!(formatter, "cannot read {}: {source}", path.display())
            }
            Self::Git { directory, message } => write!(
                formatter,
                "cannot list the Git checkout at {}: {message}. Check that `git status` works there",
                directory.display()
            ),
        }
    }
}

impl std::error::Error for SnapshotError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::Git { .. } => None,
        }
    }
}

impl fmt::Display for PathBaseMismatch {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "the snapshots use different path bases: the workspace is at {:?} below the root in one and at {:?} in the other",
            self.before, self.after
        )
    }
}

impl std::error::Error for PathBaseMismatch {}
