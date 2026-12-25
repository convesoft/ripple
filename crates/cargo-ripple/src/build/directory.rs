//! The directory that a caller chooses for the instrumented build. It belongs to one checkout, and
//! Ripple proves that before Cargo writes there.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs::{self, DirBuilder, DirEntry, File, Metadata, OpenOptions};
use std::io::{self, ErrorKind, Read as _, Write as _};
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::path::{Component, Path, PathBuf};

use rustix::fs::OFlags;
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use target_spec::Triple;

use super::BuildOutput;
use crate::baseline::store::{destination, overlapping};
use crate::config::Workspace;
use crate::nextest::Nextest;
use crate::process;

/// Each directory that Ripple builds in holds this file. It names the checkout that owns the
/// directory, and a collection locks it.
pub(super) const MARK_NAME: &str = ".ripple-build-dir";
const MARK_VERSION: u32 = 1;

/// What ordinary builds and Ripple itself create in the ordinary target directory, besides the
/// directories for profiles and targets.
const RESERVED: [&str; 5] = ["ripple", "tmp", "doc", "package", "nextest"];

/// Cargo creates each of these in every directory that holds intermediate files. A collection keeps
/// those apart, so it never leaves one beside the programs.
const INTERMEDIATE: [&str; 3] = [".rustc_info.json", ".cargo-build-lock", ".fingerprint"];

#[derive(Deserialize, Eq, PartialEq, Serialize)]
pub(super) struct Mark {
    version: u32,
    workspace: PathBuf,
    /// Whether a caller chose the directory. Nobody can choose one that Ripple chose before.
    chosen: bool,
}

/// What decides whether a directory can be used.
pub(crate) struct Request<'a> {
    pub nextest: &'a Nextest,
    pub workspace: &'a Workspace,
    /// The reported root, which is canonical.
    pub root: &'a Path,
    pub baseline: &'a Path,
}

/// A directory that this collection may write to until the value is dropped.
pub(crate) struct Claim {
    /// This path has no link in it.
    pub path: PathBuf,
    layout: Layout,
    _lock: File,
}

/// Take the directory at `path` for the workspace, or say why the build cannot go there. A refusal
/// leaves everything as it was.
// @mara implements REQ-BUILD-DIRECTORY
// @mara implements ADR-BUILD-DIRECTORY
pub(crate) fn claim(path: &Path, request: &Request<'_>) -> Result<Claim, String> {
    let path = resolved(path)?;
    let layout = Layout::of(request.nextest)?;
    require_own_place(&path, request, &layout)?;
    require_unclaimed(&path, request.workspace)?;

    let mark = Mark::of(&request.workspace.root, true)?;
    let mut created = Created::default();
    let lock = match open_mark(&path)? {
        Some((lock, found)) => {
            if let Some(found) = &found {
                found.require(&mark, &path)?;
            }
            layout.require_real(&path)?;
            require_no_ordinary_build(&path)?;
            if found.is_none() {
                require_no_outputs(&path, &layout)?;
                write_mark(&lock, &mark, &path)?;
            }
            lock
        }
        None => {
            if path.exists() {
                layout.require_real(&path)?;
                require_no_outputs(&path, &layout)?;
            }
            created.directories(&path, request.workspace)?;
            created.mark(&path, &mark)?
        }
    };
    // Another checkout can have claimed a directory above or below since the first look. Both look
    // again once their marks exist, so at least one of them notices.
    if resolved(&path)? != path {
        return Err(format!("another program replaced {}", path.display()));
    }
    require_unclaimed(&path, request.workspace)?;
    require_no_marks_below(&path)?;
    created.keep();
    Ok(Claim {
        path,
        layout,
        _lock: lock,
    })
}

impl Claim {
    /// A build script can put a link in place of an output directory. Nothing can prevent that, but
    /// the tests must not run what the build then left elsewhere.
    // @mara implements ADR-BUILD-DIRECTORY
    pub fn require_inside(&self, output: &BuildOutput) -> Result<(), String> {
        self.layout.require_real(&self.path)?;
        let artifacts = output.artifacts.iter().map(|artifact| &artifact.path);
        for path in artifacts.chain(&output.shared_libraries) {
            let real = fs::canonicalize(path).map_err(cannot("find", path))?;
            if !real.starts_with(&self.path) {
                return Err(leaves(path, &self.path));
            }
        }
        Ok(())
    }
}

/// Whether the usual directory of a collection, below `target`, lies in one that a caller chose.
// @mara implements ADR-BUILD-DIRECTORY
pub(crate) fn require_usual_place(workspace: &Workspace) -> Result<(), String> {
    let target = destination(&workspace.target_directory).map_err(|error| error.reason())?;
    require_unclaimed(&target.join("ripple"), workspace)
}

/// Mark the directory that Ripple chose, so that no caller can choose it or one around it.
// @mara implements ADR-BUILD-DIRECTORY
pub(super) fn mark_usual(directory: &Path, workspace: &Path) -> Result<(), String> {
    let path = directory.join(MARK_NAME);
    let content = Mark::of(workspace, false)?.text();
    if fs::read(&path).is_ok_and(|found| found == content) {
        return Ok(());
    }
    // Another process can be building here. Replace the file in one step.
    let staged = directory.join(format!("mark-{}", std::process::id()));
    let write = || {
        fs::write(&staged, content)?;
        fs::rename(&staged, &path)
    };
    write().map_err(cannot("write", &path))
}

impl Mark {
    fn of(workspace: &Path, chosen: bool) -> Result<Self, String> {
        let workspace = fs::canonicalize(workspace).map_err(cannot("find", workspace))?;
        Ok(Self {
            version: MARK_VERSION,
            workspace,
            chosen,
        })
    }

    fn text(&self) -> Vec<u8> {
        // Cargo names the workspace in JSON, so its path is valid Unicode.
        let mut text = serde_json::to_vec(self).unwrap_or_default();
        text.push(b'\n');
        text
    }

    fn require(&self, own: &Self, directory: &Path) -> Result<(), String> {
        if self == own {
            return Ok(());
        }
        Err(format!(
            "{} belongs to the checkout at {}",
            directory.display(),
            self.workspace.display()
        ))
    }
}

/// The names of the directories that Cargo puts outputs into.
struct Layout {
    profiles: BTreeSet<String>,
    /// The requested targets. The names of the others are known.
    targets: BTreeSet<String>,
}

impl Layout {
    fn of(nextest: &Nextest) -> Result<Self, String> {
        let text = |value: &OsStr| value.to_string_lossy().into_owned();
        let mut profiles = BTreeSet::from(["debug".to_owned(), "release".to_owned()]);
        let requested = nextest.option_values("--cargo-profile");
        profiles.extend(requested.iter().map(|name| text(name)));

        let configuration: Json = nextest
            .cargo_config()
            .map_err(|error| format!("cannot read the configuration of Cargo: {error}"))?;
        let configured = match configuration.pointer("/build/target") {
            Some(Json::Array(targets)) => targets.clone(),
            target => target.cloned().into_iter().collect(),
        };
        let mut targets: Vec<_> = nextest.option_values("--target");
        targets.extend(nextest.variable("CARGO_BUILD_TARGET"));
        targets.extend(configured.iter().filter_map(Json::as_str).map(Into::into));
        let targets = targets.iter().map(|target| {
            // The directory for a specification of the user has the name of the file.
            let name = Path::new(target);
            match name.extension().is_some_and(|found| found == "json") {
                true => text(name.file_stem().unwrap_or(target)),
                false => text(target),
            }
        });
        Ok(Self {
            profiles,
            targets: targets.collect(),
        })
    }

    fn is_profile(&self, name: &OsStr) -> bool {
        name.to_str()
            .is_some_and(|name| self.profiles.contains(name))
    }

    fn is_target(&self, name: &OsStr) -> bool {
        name.to_str().is_some_and(|name| {
            self.targets.contains(name) || Triple::new_strict(name.to_owned()).is_ok()
        })
    }

    /// Every directory for final artifacts that exists below `directory`.
    fn programs(&self, directory: &Path) -> Result<Vec<PathBuf>, String> {
        let mut found = Vec::new();
        for entry in entries(directory)? {
            if self.is_profile(&entry.file_name()) {
                found.push(entry.path());
            } else if self.is_target(&entry.file_name()) && is_directory(&entry)? {
                let inner = entries(&entry.path())?.into_iter();
                let inner = inner.filter(|entry| self.is_profile(&entry.file_name()));
                found.extend(inner.map(|entry| entry.path()));
            }
        }
        Ok(found)
    }

    /// Cargo follows a link in place of a directory that it writes to. It also writes some files in
    /// place, which changes whatever else has the same content through a link.
    fn require_real(&self, directory: &Path) -> Result<(), String> {
        let inside = |path: &Path| match fs::symlink_metadata(path) {
            Ok(found) if found.is_dir() => Ok(true),
            Ok(_) => Err(leaves(path, directory)),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
            Err(error) => Err(cannot("read", path)(error)),
        };
        for entry in entries(directory)? {
            let name = entry.file_name();
            let is_output = ["ripple", "tmp"].iter().any(|own| name == *own);
            if is_output || self.is_profile(&name) || self.is_target(&name) {
                inside(&entry.path())?;
            }
        }
        for programs in self.programs(directory)? {
            let examples = programs.join("examples");
            let mut places = vec![programs];
            inside(&places[0])?;
            if inside(&examples)? {
                places.push(examples);
            }
            for place in places {
                for entry in entries(&place)? {
                    let metadata = metadata(&entry)?;
                    let is_own = metadata.is_file() && metadata.nlink() == 1;
                    if is_record(&entry) && !is_own {
                        return Err(leaves(&entry.path(), directory));
                    }
                }
            }
        }
        for entry in entries(&directory.join("ripple"))? {
            if metadata(&entry)?.is_symlink() {
                return Err(leaves(&entry.path(), directory));
            }
            let build = entry.path().join("build");
            if is_directory(&entry)? && inside(&build)? {
                self.require_real(&build)?;
            }
        }
        Ok(())
    }
}

/// Whether Cargo keeps this file for itself beside the programs: a lock or a list of sources.
fn is_record(entry: &DirEntry) -> bool {
    let name = entry.file_name();
    name.as_encoded_bytes().starts_with(b".cargo-") || name.as_encoded_bytes().ends_with(b".d")
}

/// The directory that the system reaches through `path`. The part that does not exist yet has
/// neither a link nor a `..` in it, so creating it leads nowhere else.
fn resolved(path: &Path) -> Result<PathBuf, String> {
    let path = std::path::absolute(path).map_err(cannot("find", path))?;
    let (mut found, mut missing) = (PathBuf::new(), false);
    for part in path.components() {
        if part == Component::ParentDir {
            if missing {
                return Err(format!(
                    "{} has a `..` after {}, which does not exist",
                    path.display(),
                    found.display()
                ));
            }
            found.pop();
            continue;
        }
        found.push(part);
        if missing {
            continue;
        }
        let metadata = match fs::symlink_metadata(&found) {
            Err(error) if error.kind() == ErrorKind::NotFound => {
                missing = true;
                continue;
            }
            metadata => metadata.map_err(cannot("read", &found))?,
        };
        if metadata.is_symlink() {
            found = match fs::canonicalize(&found) {
                Err(error) if error.kind() == ErrorKind::NotFound => {
                    return Err(format!("the link {} leads to nothing", found.display()));
                }
                real => real.map_err(cannot("follow", &found))?,
            };
        }
        if !found.is_dir() {
            return Err(format!("{} is not a directory", found.display()));
        }
    }
    let Some(text) = found.to_str() else {
        // Cargo takes one of the paths below as text.
        let shown = found.display();
        return Err(format!("the path {shown} is not valid UTF-8"));
    };
    // LLVM expands the first in the name of a profile, and Cargo the others in its build directory.
    // Neither offers an escape.
    match text.chars().find(|char| ['%', '{', '}'].contains(char)) {
        Some(char) => Err(format!("the path {text} contains `{char}`")),
        None => Ok(found),
    }
}

/// Refuse a place whose files have another meaning: the outputs of ordinary builds, inputs of the
/// workspace, or the baseline.
fn require_own_place(path: &Path, request: &Request<'_>, layout: &Layout) -> Result<(), String> {
    let shown = path.display();
    let workspace = request.workspace;
    for ordinary in &workspace.ordinary_directories {
        let ordinary = destination(ordinary).map_err(|error| error.reason())?;
        if ordinary.starts_with(path) {
            return Err(format!(
                "ordinary builds of the workspace write to {}, and an instrumented program in \
                 {shown} could take the place of an ordinary one",
                ordinary.display()
            ));
        }
        let below = path.strip_prefix(&ordinary).ok();
        if let Some(Component::Normal(name)) = below.and_then(|below| below.components().next())
            && (RESERVED.iter().any(|reserved| name == *reserved)
                || layout.is_profile(name)
                || layout.is_target(name))
        {
            return Err(format!(
                "`{}` is a name that Cargo or Ripple uses in {}",
                name.display(),
                ordinary.display()
            ));
        }
    }
    let mut sources = vec![request.root.to_owned()];
    for directory in workspace.directories() {
        sources.push(destination(directory).map_err(|error| error.reason())?);
    }
    if let Some(source) = sources.iter().find(|source| source.starts_with(path)) {
        return Err(format!(
            "{shown} holds sources of the workspace, such as {}",
            source.display()
        ));
    }
    // Every command leaves out the files that lie there, and no others.
    // @mara implements ADR-COLLECTION-INPUTS
    let outputs = &workspace.output_directories;
    let is_output = outputs
        .iter()
        .any(|output| path != output && path.starts_with(output));
    if !is_output && let Some(source) = sources.iter().find(|source| path.starts_with(source)) {
        return Err(format!(
            "{shown} lies in the checkout at {}, outside the target directory, so its files are \
             inputs of the tests",
            source.display()
        ));
    }
    match overlapping(path, request.baseline).map_err(|error| error.reason())? {
        Some(taken) => Err(format!(
            "{} belongs to the baseline at {}, which a build in {shown} could damage",
            taken.display(),
            request.baseline.display()
        )),
        None => Ok(()),
    }
}

/// Refuse a directory below one that Ripple builds in, or below the outputs of another build. Only
/// the ordinary target directory of the workspace can hold a chosen one.
fn require_unclaimed(path: &Path, workspace: &Workspace) -> Result<(), String> {
    let mut ordinary = Vec::new();
    for directory in &workspace.ordinary_directories {
        ordinary.push(destination(directory).map_err(|error| error.reason())?);
    }
    for directory in path.ancestors().skip(1) {
        refuse_mark(directory)?;
        if !ordinary.iter().any(|own| own == directory)
            && let Some(output) = intermediate(directory)?
        {
            return Err(holds_outputs(directory, &output));
        }
    }
    Ok(())
}

fn refuse_mark(directory: &Path) -> Result<(), String> {
    let path = directory.join(MARK_NAME);
    if !exists(&path)? {
        return Ok(());
    }
    let owner =
        open(&path, OpenOptions::new().read(true)).and_then(|mut file| read_mark(&mut file, &path));
    Err(match owner {
        Ok(Some(mark)) => format!(
            "{} belongs to the checkout at {}",
            directory.display(),
            mark.workspace.display()
        ),
        // Someone is about to write it, or it cannot be read.
        _ => format!("{} belongs to another collection", directory.display()),
    })
}

/// Refuse the outputs of an ordinary build. One can come after the directory got its mark.
fn require_no_ordinary_build(directory: &Path) -> Result<(), String> {
    let mut level = vec![directory.to_owned()];
    // Such a build writes to the directory, and to those for the profile and the target.
    for _ in 0..3 {
        let mut next = Vec::new();
        for place in level {
            if let Some(output) = intermediate(&place)? {
                return Err(holds_outputs(directory, &output));
            }
            for entry in entries(&place)? {
                if is_directory(&entry)? && entry.path() != directory.join("ripple") {
                    next.push(entry.path());
                }
            }
        }
        level = next;
    }
    Ok(())
}

fn intermediate(directory: &Path) -> Result<Option<PathBuf>, String> {
    for name in INTERMEDIATE {
        let path = directory.join(name);
        if exists(&path)? {
            return Ok(Some(path));
        }
    }
    Ok(None)
}

/// Refuse a directory without a mark that holds more than files of the caller. In a directory for
/// programs, those are plain files and links to such, without a record of Cargo.
fn require_no_outputs(directory: &Path, layout: &Layout) -> Result<(), String> {
    let private = directory.join("ripple");
    if exists(&private)? {
        return Err(holds_outputs(directory, &private));
    }
    for programs in layout.programs(directory)? {
        for entry in entries(&programs)? {
            let is_file = fs::metadata(entry.path()).is_ok_and(|metadata| metadata.is_file());
            if !is_file || is_record(&entry) {
                return Err(holds_outputs(directory, &entry.path()));
            }
        }
    }
    below(directory, &mut |entry| {
        let name = entry.file_name();
        if name == MARK_NAME && entry.path().parent() != Some(directory) {
            return refuse_mark(entry.path().parent().unwrap_or(directory));
        }
        let is_output = INTERMEDIATE.iter().any(|output| name == *output)
            || name.as_encoded_bytes().starts_with(b".cargo-")
                && name.as_encoded_bytes().ends_with(b"lock");
        match is_output {
            true => Err(holds_outputs(directory, &entry.path())),
            false => Ok(()),
        }
    })
}

fn require_no_marks_below(directory: &Path) -> Result<(), String> {
    below(directory, &mut |entry| match entry.path().parent() {
        Some(parent) if entry.file_name() == MARK_NAME && parent != directory => {
            refuse_mark(parent)
        }
        _ => Ok(()),
    })
}

/// Visit everything below the directory, without following a link. The private files of Ripple are
/// many and hold no directory of another checkout.
fn below(
    directory: &Path,
    visit: &mut impl FnMut(&DirEntry) -> Result<(), String>,
) -> Result<(), String> {
    let private = directory.join("ripple");
    let mut pending = vec![directory.to_owned()];
    while let Some(place) = pending.pop() {
        process::check().map_err(|error| error.to_string())?;
        for entry in entries(&place)? {
            visit(&entry)?;
            if is_directory(&entry)? && entry.path() != private {
                pending.push(entry.path());
            }
        }
    }
    Ok(())
}

/// The locked mark of the directory, if there is a file, and its content. An empty file is what a
/// collection leaves that was killed before it wrote the mark.
fn open_mark(directory: &Path) -> Result<Option<(File, Option<Mark>)>, String> {
    let path = directory.join(MARK_NAME);
    if !exists(&path)? {
        return Ok(None);
    }
    let mut file = open(&path, OpenOptions::new().read(true).write(true))?;
    lock(&file, &path)?;
    let mark = read_mark(&mut file, &path)?;
    Ok(Some((file, mark)))
}

/// Open a regular file. This neither follows a link nor waits for the other end of a pipe.
fn open(path: &Path, options: &mut OpenOptions) -> Result<File, String> {
    let irregular = || format!("{} is not a regular file", path.display());
    // Opening a device can already have an effect.
    let is_file = |metadata: Metadata| metadata.is_file();
    if !fs::symlink_metadata(path).is_ok_and(is_file) {
        return Err(irregular());
    }
    let flags = OFlags::NOFOLLOW | OFlags::NONBLOCK;
    let file = options.custom_flags(flags.bits().cast_signed()).open(path);
    let file = file.map_err(cannot("open", path))?;
    match file.metadata().is_ok_and(is_file) {
        true => Ok(file),
        false => Err(irregular()),
    }
}

/// Take the file for the whole collection, or fail at once.
fn lock(file: &File, path: &Path) -> Result<(), String> {
    let used = || {
        let directory = path.parent().unwrap_or(path);
        format!("another collection is using {}", directory.display())
    };
    file.try_lock().map_err(|error| match error {
        fs::TryLockError::WouldBlock => used(),
        fs::TryLockError::Error(error) => cannot("lock", path)(error),
    })?;
    // The one that had the lock can have removed the file.
    let number = |metadata: Metadata| (metadata.dev(), metadata.ino());
    let (held, named) = (file.metadata(), fs::symlink_metadata(path));
    match (held.map(number), named.map(number)) {
        (Ok(held), Ok(named)) if held == named => Ok(()),
        _ => Err(used()),
    }
}

fn read_mark(file: &mut File, path: &Path) -> Result<Option<Mark>, String> {
    let mut text = Vec::new();
    file.read_to_end(&mut text).map_err(cannot("read", path))?;
    if text.is_empty() {
        return Ok(None);
    }
    let mark = serde_json::from_slice(&text).map_err(io::Error::from);
    mark.map(Some).map_err(cannot("read", path))
}

fn write_mark(mut file: &File, mark: &Mark, directory: &Path) -> Result<(), String> {
    let path = directory.join(MARK_NAME);
    file.write_all(&mark.text()).map_err(cannot("write", &path))
}

/// What a claim created. Unless it is kept, it disappears again.
#[derive(Default)]
struct Created {
    directories: Vec<PathBuf>,
    files: Vec<PathBuf>,
}

impl Created {
    /// Create the directory and those above it, each of which must not exist yet.
    fn directories(&mut self, path: &Path, workspace: &Workspace) -> Result<(), String> {
        let missing: Vec<_> = path.ancestors().take_while(|path| !path.exists()).collect();
        for directory in missing.into_iter().rev() {
            let result = DirBuilder::new().create(directory);
            result.map_err(cannot("create", directory))?;
            self.directories.push(directory.into());
            let is_target =
                |target: &PathBuf| destination(target).is_ok_and(|target| target == directory);
            if directory == path || workspace.ordinary_directories.iter().any(is_target) {
                let tag = mark_cache(directory).map_err(cannot("write to", directory))?;
                self.files.push(tag);
            }
        }
        Ok(())
    }

    /// Create the mark and lock it.
    fn mark(&mut self, directory: &Path, mark: &Mark) -> Result<File, String> {
        let path = directory.join(MARK_NAME);
        let mut options = File::options();
        let file = options.read(true).write(true).create_new(true).open(&path);
        let mut file = file.map_err(cannot("create", &path))?;
        lock(&file, &path)?;
        // Another collection can have had the lock in between and be gone again.
        if read_mark(&mut file, &path)?.is_some() {
            return Err(format!(
                "another collection has just used {}",
                directory.display()
            ));
        }
        self.files.push(path);
        write_mark(&file, mark, directory)?;
        Ok(file)
    }

    fn keep(&mut self) {
        self.files.clear();
        self.directories.clear();
    }
}

impl Drop for Created {
    fn drop(&mut self) {
        for file in &self.files {
            let _ = fs::remove_file(file);
        }
        // This leaves a directory that something else has a file in.
        for directory in self.directories.iter().rev() {
            let _ = fs::remove_dir(directory);
        }
    }
}

/// Mark a directory that Ripple has just created as a cache, as Cargo does for its own. The mark
/// tells backup tools, and a later request that uses another target directory, to leave this one
/// out.
pub(super) fn mark_cache(directory: &Path) -> io::Result<PathBuf> {
    let path = directory.join("CACHEDIR.TAG");
    File::create_new(&path)?.write_all(
        b"Signature: 8a477f597d28d172789f06886806bc55\n\
          # This file is a cache directory tag created by cargo-ripple.\n\
          # For information about cache directory tags see https://bford.info/cachedir/\n",
    )?;
    Ok(path)
}

/// The entries of a directory. A missing one has none.
fn entries(directory: &Path) -> Result<Vec<DirEntry>, String> {
    let entries = match fs::read_dir(directory) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries.and_then(Iterator::collect),
    };
    entries.map_err(cannot("read", directory))
}

fn metadata(entry: &DirEntry) -> Result<Metadata, String> {
    entry.metadata().map_err(cannot("read", &entry.path()))
}

/// Whether this is a directory itself and no link to one.
fn is_directory(entry: &DirEntry) -> Result<bool, String> {
    let kind = entry.file_type().map_err(cannot("read", &entry.path()))?;
    Ok(kind.is_dir())
}

/// Whether something has this name, even a link that leads to nothing.
fn exists(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            Ok(false)
        }
        Err(error) => Err(cannot("read", path)(error)),
    }
}

fn holds_outputs(directory: &Path, output: &Path) -> String {
    format!(
        "{} holds outputs of another build, such as {}",
        directory.display(),
        output.display()
    )
}

fn leaves(path: &Path, directory: &Path) -> String {
    format!(
        "what Cargo writes to {} would leave the directory {}",
        path.display(),
        directory.display()
    )
}

fn cannot(action: &str, path: &Path) -> impl FnOnce(io::Error) -> String {
    move |error| format!("cannot {action} {}: {error}", path.display())
}
