//! Maps LLVM profiles to the Rust items and programs that one attempt ran.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::ops::Range;
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Mutex;

use object::{Object as _, ReadCache};
use rustix::fs::{Mode, OFlags, openat};
use serde::Deserialize;
use serde::de::IgnoredAny;
use tempfile::TempDir;

use super::runner::{Profiles, Session};
use super::{AttemptId, descriptor_path};
use crate::build::{ArtifactId, BuildOutput};
use crate::items::rust::RustSource;
use crate::items::{ItemId, SourcePath};
use crate::nextest::{Platforms, TestBinaryId, TestSuite};
use crate::process;

/// What a test process and its instrumented descendants ran.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Coverage {
    pub items: BTreeSet<ItemId>,
    /// Test binaries, executables and examples that ran, including as copies. Loading a shared
    /// library does not count as running a program that links it.
    pub programs: BTreeSet<ArtifactId>,
    /// Compiled files with hits that match no known item, such as a macro outside every
    /// function. Canonical paths.
    pub unmapped: BTreeSet<PathBuf>,
    /// Paths with hits that match no compiled file, as LLVM names them. This includes generated
    /// code and source paths rewritten by the compiler. Nothing tells which file ran. A path of the
    /// toolchain's standard library is absent if any edit to the code behind it selects the test.
    pub unresolved: BTreeSet<PathBuf>,
}

/// Only `Recorded` can support leaving a test out.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AttemptCoverage {
    /// Every profile was usable and the test process left one. A child that left no profile
    /// goes unnoticed (RISK-LOST-CHILD).
    Recorded(Coverage),
    /// These hits are real, but others are known to be lost.
    Incomplete { known: Coverage, reason: String },
    /// The attempt ran and left no profile.
    Missing,
    /// The attempt left profiles, and none of them was usable.
    Unusable(String),
}

/// What one attempt left, before the other attempts of its test are known.
struct Mapping {
    coverage: AttemptCoverage,
    /// Paths with hits in the standard library, which `coverage` lacks.
    standard_library: BTreeSet<PathBuf>,
    /// Whether every instrumented file that ran is a program of the test's own package. `false` if
    /// nothing shows what ran.
    own_programs: bool,
}

impl From<AttemptCoverage> for Mapping {
    /// For an attempt without usable profiles.
    fn from(coverage: AttemptCoverage) -> Self {
        Self {
            coverage,
            standard_library: BTreeSet::new(),
            own_programs: false,
        }
    }
}

/// A built file with its own coverage map.
struct Object {
    build_id: String,
    path: PathBuf,
    /// `None` for a shared library.
    program: Option<ArtifactId>,
}

/// A local source file as it was before the tests started.
struct Source {
    /// `None` outside the item root.
    items: Option<RustSource>,
    line_starts: Vec<usize>,
    end: usize,
}

pub(super) struct Mapper {
    profdata: PathBuf,
    cov: PathBuf,
    objects: Vec<Object>,
    sources: HashMap<PathBuf, Source>,
    /// From [`standard_library`]. Empty if its hits must count as unresolved.
    standard_library: Vec<PathBuf>,
}

#[derive(Deserialize)]
struct Export {
    data: Vec<ExportData>,
}

#[derive(Deserialize)]
struct ExportData {
    functions: Vec<ExportFunction>,
}

#[derive(Deserialize)]
struct ExportFunction {
    name: String,
    count: u64,
    filenames: Vec<PathBuf>,
    regions: Vec<Region>,
}

/// First line and column, last line and column, count, file, expanded file, kind.
#[derive(Deserialize)]
struct Region(usize, usize, usize, usize, u64, usize, IgnoredAny, u64);

const CODE_REGION: u64 = 0;

/// A private copy of the profiles that one attempt left. LLVM's tools work in its directory.
///
/// A process that outlives its test can change the attempt directory at any time. Nothing reads
/// that directory after this copy, so every check and every use see the same bytes. The directory
/// is new and holds only names that Ripple chose.
struct Snapshot {
    directory: TempDir,
    /// The original names of the copied profiles. None of them is empty.
    profiles: Vec<OsString>,
    /// Why hits are lost, if the file system can tell.
    lost: Option<String>,
}

const MERGED: &str = "merged.profdata";

/// The copy of a profile, by its position.
///
/// LLVM's input list has no quoting. It skips a line that starts with `#`, trims spaces, and takes
/// the text before a comma for a weight. A test can choose any name for a profile.
fn raw_name(index: usize) -> String {
    format!("{index}.profraw")
}

impl Snapshot {
    /// Fails only if Ripple cannot list the attempt directory or write the copy.
    // @mara implements REQ-PROFILE-RECOVERY
    // @mara implements ADR-PROFILE-CHECKS
    fn take(session: &Session, attempt: &File) -> io::Result<Self> {
        // Another directory in this place is not Ripple's to change.
        let owner = if Session::created(attempt) {
            Some(attempt.metadata()?.uid())
        } else {
            None
        };
        let mut snapshot = Self {
            directory: tempfile::tempdir_in(session.directory())?,
            profiles: Vec::new(),
            lost: None,
        };
        for entry in fs::read_dir(descriptor_path(attempt))? {
            let name = entry?.file_name();
            // `Path::extension` finds none in a file named `.profraw`.
            if !name.as_encoded_bytes().ends_with(b".profraw") {
                continue;
            }
            match open_profile(attempt, &name, owner) {
                Ok(mut profile) => {
                    let copy = snapshot
                        .directory
                        .path()
                        .join(raw_name(snapshot.profiles.len()));
                    // An empty or partial copy is written again or removed with the directory.
                    match copy_profile(&mut profile, &mut File::create(copy)?)? {
                        Ok(0) => snapshot.lost = Some("a process left an empty profile".to_owned()),
                        Ok(_) => snapshot.profiles.push(name),
                        Err(error) => snapshot.lost = Some(unreadable(&error)),
                    }
                }
                Err(error) => snapshot.lost = Some(unreadable(&error)),
            }
        }
        if owner.is_none() {
            snapshot.lost = Some("the directory for its profiles was replaced".to_owned());
        }
        Ok(snapshot)
    }

    fn command(&self, tool: &Path) -> Command {
        let mut command = Command::new(tool);
        command.current_dir(self.directory.path());
        command
    }
}

fn unreadable(error: &io::Error) -> String {
    format!("a profile is unreadable: {error}")
}

/// Returns the number of bytes copied. A profile that cannot be read costs its own hits, so that
/// error is the inner one. A copy that cannot be written stops the collection.
fn copy_profile(
    profile: &mut impl Read,
    copy: &mut impl Write,
) -> io::Result<Result<u64, io::Error>> {
    let mut buffer = vec![0; 1 << 16];
    let mut copied = 0;
    loop {
        match profile.read(&mut buffer) {
            Ok(0) => return Ok(Ok(copied)),
            Ok(count) => {
                copy.write_all(&buffer[..count])?;
                copied += count as u64;
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Ok(Err(error)),
        }
    }
}

/// A child with a restrictive umask leaves a profile without read permission. Only a regular
/// file of `owner` with a single name belongs to Ripple. A link can lead to a user's file.
///
/// The file can be replaced at any time. One descriptor therefore serves for the checks, the
/// change, and the read. `O_PATH` opens a file without read permission.
// @mara implements REQ-PROFILE-RECOVERY
// @mara implements ADR-PROFILE-CHECKS
fn open_profile(directory: &File, name: &OsStr, owner: Option<u32>) -> io::Result<File> {
    let flags = OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let file = File::from(openat(directory, name, flags, Mode::empty())?);
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(io::Error::other("not a regular file"));
    }
    // A second name can lead to the profile of another attempt, which holds hits of another test.
    if metadata.nlink() != 1 {
        return Err(io::Error::other("the file has another name"));
    }
    let path = descriptor_path(&file);
    match File::open(&path) {
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            if owner != Some(metadata.uid()) {
                return Err(error);
            }
            let mut permissions = metadata.permissions();
            permissions.set_mode(permissions.mode() | 0o400);
            fs::set_permissions(&path, permissions)?;
            File::open(&path)
        }
        opened => opened,
    }
}

impl Export {
    /// A test can replace itself with the same binary running a different test.
    /// Even the PID and build ID agree then. Keep the crate name so a hit in a
    /// child cannot stand in for the test. If several symbols share the full
    /// name, a zero count on any of them makes the evidence ambiguous.
    fn missed_test(&self, qualified_test: &str) -> bool {
        self.data
            .iter()
            .flat_map(|data| &data.functions)
            .filter(|function| function.count == 0)
            .any(|function| {
                format!("{:#}", rustc_demangle::demangle(&function.name)) == qualified_test
            })
    }
}

impl Mapper {
    // @mara implements ADR-BUILD-IDS
    pub fn new(platforms: &Platforms, output: &BuildOutput, root: &Path) -> io::Result<Self> {
        let host = platforms
            .host
            .libdir
            .path
            .as_deref()
            .and_then(Path::parent)
            .ok_or_else(|| io::Error::other("nextest could not locate the Rust toolchain"))?;
        let tools = host.join("bin");
        let tool = |name: &str| {
            let path = tools.join(name);
            if path.is_file() {
                return Ok(path);
            }
            Err(io::Error::other(format!(
                "{} is missing. Run `rustup component add llvm-tools`",
                path.display()
            )))
        };
        let programs = output
            .artifacts
            .iter()
            .map(|artifact| (&artifact.path, Some(artifact.id.clone())));
        let libraries = output.shared_libraries.iter().map(|path| (path, None));
        let objects = programs
            .chain(libraries)
            .map(|(path, program)| {
                Ok(Object {
                    build_id: build_id(path)?,
                    path: path.clone(),
                    program,
                })
            })
            .collect::<io::Result<_>>()?;
        let root = root.canonicalize()?;
        // Such a hit does not name the file that uses the macro. It is safe to drop only if an edit
        // to any local source selects the tests that can use it. Edits outside the root do not.
        let inside = output.sources.iter().all(|path| path.starts_with(&root));
        let standard_library = if output.traceable && inside {
            standard_library(host, &root)?
        } else {
            Vec::new()
        };
        let sources = output
            .sources
            .iter()
            .map(|path| Ok((path.clone(), Source::read(path, &root)?)))
            .collect::<io::Result<_>>()?;
        Ok(Self {
            profdata: tool("llvm-profdata")?,
            cov: tool("llvm-cov")?,
            objects,
            sources,
            standard_library,
        })
    }

    /// Map every attempt, several at a time.
    pub fn map(
        &self,
        suite: &TestSuite,
        session: &Session,
        attempts: &BTreeMap<AttemptId, Profiles>,
    ) -> io::Result<BTreeMap<AttemptId, AttemptCoverage>> {
        let queue = Mutex::new(attempts.iter());
        let work = || {
            let mut mapped = Vec::new();
            loop {
                let next = queue.lock().expect("no worker panics here").next();
                let Some((attempt, profiles)) = next else {
                    return Ok(mapped);
                };
                process::check()?;
                let test = &attempt.test;
                let target = &suite.binaries()[&test.binary].name;
                let function = format!("{}::{}", target.replace('-', "_"), test.name);
                let mapping = self.attempt(session, &test.binary, &function, profiles)?;
                mapped.push((attempt.clone(), mapping));
            }
        };
        let workers = std::thread::available_parallelism()?.get();
        std::thread::scope(|scope| {
            let workers: Vec<_> = (0..workers.min(attempts.len()))
                .map(|_| scope.spawn(work))
                .collect();
            let mut mapped = Vec::new();
            for worker in workers {
                let result: io::Result<Vec<_>> = worker.join().expect("a worker panicked");
                mapped.extend(result?);
            }
            Ok(settle(mapped))
        })
    }

    // @mara implements REQ-ATTRIBUTION
    // @mara implements REQ-PROFILE-RECOVERY
    fn attempt(
        &self,
        session: &Session,
        binary: &TestBinaryId,
        function: &str,
        attempt: &Profiles,
    ) -> io::Result<Mapping> {
        let directory = match session.open(attempt) {
            Ok(directory) => directory,
            Err(error) => {
                let reason = format!("the directory for its profiles is unusable: {error}");
                return Ok(AttemptCoverage::Unusable(reason).into());
            }
        };
        let mut snapshot = Snapshot::take(session, &directory)?;
        let mut lost = match (snapshot.lost.take(), snapshot.profiles.is_empty()) {
            (None, true) => return Ok(AttemptCoverage::Missing.into()),
            (Some(reason), true) => return Ok(AttemptCoverage::Unusable(reason).into()),
            (lost, false) => lost,
        };
        let all: Vec<_> = (0..snapshot.profiles.len()).map(raw_name).collect();
        let mut merged = self.merge(&snapshot, &all, MERGED)?;
        if !merged.status.success() {
            // One bad profile fails the merge of all of them.
            let (usable, reason) = self.convert_each(&snapshot)?;
            if usable.is_empty() {
                return Ok(unusable(&merged).into());
            }
            // LLVM can also reject the combination of profiles that it accepts alone.
            lost = Some(reason.unwrap_or_else(|| stderr(&merged)));
            merged = self.merge(&snapshot, &usable, MERGED)?;
        }
        if !merged.status.success() {
            return Ok(unusable(&merged).into());
        }
        let shown = self.binary_ids(&snapshot, MERGED)?;
        if !shown.status.success() {
            return Ok(unusable(&shown).into());
        }
        let ids = binary_ids(&String::from_utf8_lossy(&shown.stdout));
        let objects: Vec<_> = self
            .objects
            .iter()
            .filter(|object| ids.contains(&object.build_id))
            .collect();

        let mut coverage = Coverage {
            programs: objects.iter().filter_map(|o| o.program.clone()).collect(),
            ..Coverage::default()
        };
        // An edit to a declaration outside every function selects the tests of its package and of the
        // packages that depend on it. That covers all code in the programs of the test's own
        // package, but not a program of another one. A shared library names no package.
        let own_programs = objects.iter().all(|object| {
            let program = object.program.as_ref();
            program.is_some_and(|program| *program.parts().1 == binary.package)
        });
        let mut standard_library = BTreeSet::new();
        let mut missed_test = false;
        if !objects.is_empty() {
            let mut export = snapshot.command(&self.cov);
            // The filter drops the per-file summaries. The functions stay.
            export.args([
                "export",
                "--format=text",
                "--ignore-filename-regex=.",
                "--instr-profile",
            ]);
            export.arg(MERGED);
            for object in &objects {
                export.arg("--object").arg(&object.path);
            }
            let exported = process::output(&mut export)?;
            if !exported.status.success() {
                return Ok(unusable(&exported).into());
            }
            let export: Export = serde_json::from_slice(&exported.stdout)?;
            missed_test = export.missed_test(function);
            standard_library = self.add_hits(&mut coverage, &export);
        }

        let known: BTreeSet<_> = self.objects.iter().map(|object| &object.build_id).collect();
        let reason = if let Some(lost) = lost {
            Some(lost)
        } else if ids.iter().any(|id| !known.contains(id)) {
            Some("a program outside the instrumented build also wrote a profile".to_owned())
        } else if !self.has_test_profile(&snapshot, binary, attempt.test_pid, &objects)? {
            Some("the test process left no profile".to_owned())
        } else if missed_test {
            Some(format!(
                "the profile contains a zero count for test function {function}"
            ))
        } else {
            None
        };
        Ok(Mapping {
            coverage: match reason {
                None => AttemptCoverage::Recorded(coverage),
                Some(reason) => AttemptCoverage::Incomplete {
                    known: coverage,
                    reason,
                },
            },
            standard_library,
            own_programs,
        })
    }

    fn merge(&self, snapshot: &Snapshot, inputs: &[String], to: &str) -> io::Result<Output> {
        // A test can start more children than one command line can name.
        let list = "inputs";
        fs::write(snapshot.directory.path().join(list), inputs.join("\n"))?;
        let mut command = snapshot.command(&self.profdata);
        command.args(["merge", "--sparse", "--input-files", list, "-o", to]);
        process::output(&mut command)
    }

    fn binary_ids(&self, snapshot: &Snapshot, profile: &str) -> io::Result<Output> {
        let mut command = snapshot.command(&self.profdata);
        command.args(["show", "--binary-ids", profile]);
        process::output(&mut command)
    }

    /// Convert each profile alone after a failed merge. Returns the converted files and why a
    /// profile was dropped.
    // @mara implements ADR-PROFILE-CHECKS
    fn convert_each(&self, snapshot: &Snapshot) -> io::Result<(Vec<String>, Option<String>)> {
        let mut usable = Vec::new();
        let mut bad = None;
        for (index, profile) in snapshot.profiles.iter().enumerate() {
            let converted = format!("{index}.profdata");
            let output = self.merge(snapshot, &[raw_name(index)], &converted)?;
            if output.status.success() {
                usable.push(converted);
            } else {
                bad.get_or_insert_with(|| {
                    format!("LLVM could not read {profile:?}: {}", stderr(&output))
                });
            }
        }
        Ok((usable, bad))
    }

    /// A child can run the same binary. A test can also replace itself with another
    /// program. Both the PID and the build ID must identify the same profile.
    fn has_test_profile(
        &self,
        snapshot: &Snapshot,
        binary: &TestBinaryId,
        test_pid: u32,
        objects: &[&Object],
    ) -> io::Result<bool> {
        let test = ArtifactId::Test(binary.clone());
        let Some(object) = objects.iter().find(|o| o.program.as_ref() == Some(&test)) else {
            return Ok(false);
        };
        let prefix = format!("{}-", test_pid);
        let from_test = |file: &OsString| file.as_encoded_bytes().starts_with(prefix.as_bytes());
        // If only one PID wrote profiles, the merged build IDs already prove the match.
        if snapshot.profiles.iter().all(from_test) {
            return Ok(true);
        }
        for (index, _) in snapshot
            .profiles
            .iter()
            .enumerate()
            .filter(|(_, file)| from_test(file))
        {
            let shown = self.binary_ids(snapshot, &raw_name(index))?;
            if shown.status.success()
                && binary_ids(&String::from_utf8_lossy(&shown.stdout)).contains(&object.build_id)
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Returns the paths with hits in the standard library, for [`settle`]. A macro such as
    /// `thread_local!` expands to functions of the user's crate that lie there.
    fn add_hits(&self, coverage: &mut Coverage, export: &Export) -> BTreeSet<PathBuf> {
        let mut standard_library = BTreeSet::new();
        let mut files = HashMap::new();
        for function in export.data.iter().flat_map(|data| &data.functions) {
            for region in &function.regions {
                let Region(line, column, end_line, end_column, count, file, _, kind) = *region;
                if count == 0 || kind != CODE_REGION {
                    continue;
                }
                let Some(path) = function.filenames.get(file) else {
                    continue;
                };
                // A remapped path can name a real file outside the build inputs.
                // Its existence does not establish that the hit was external.
                let source = files
                    .entry(path)
                    .or_insert_with(|| self.sources.get_key_value(&path.canonicalize().ok()?));
                let Some((path, source)) = *source else {
                    let paths = if is_below(path, &self.standard_library) {
                        &mut standard_library
                    } else {
                        &mut coverage.unresolved
                    };
                    paths.insert(path.clone());
                    continue;
                };
                let range = source.range((line, column), (end_line, end_column));
                let mut found = false;
                if let Some(items) = &source.items {
                    for function in items.functions_at(range) {
                        found = true;
                        coverage.items.insert(function.item.id.clone());
                    }
                }
                if !found {
                    coverage.unmapped.insert(path.clone());
                }
            }
        }
        standard_library
    }
}

/// Drop the hits in the standard library from each test whose attempts all ran only programs of
/// its own package. A failed attempt can leave the output of another program to the next one.
// @mara implements ADR-BASELINE-VALUE
fn settle(mapped: Vec<(AttemptId, Mapping)>) -> BTreeMap<AttemptId, AttemptCoverage> {
    let others: BTreeSet<_> = mapped
        .iter()
        .filter(|(_, mapping)| !mapping.own_programs)
        .map(|(attempt, _)| attempt.test.clone())
        .collect();
    let settled = mapped.into_iter().map(|(attempt, mapping)| {
        let mut coverage = mapping.coverage;
        if others.contains(&attempt.test)
            && let AttemptCoverage::Recorded(known) | AttemptCoverage::Incomplete { known, .. } =
                &mut coverage
        {
            known.unresolved.extend(mapping.standard_library);
        }
        (attempt, coverage)
    });
    settled.collect()
}

/// The directories under which the compiler names the sources of its own standard library. `host`
/// is the toolchain's `lib/rustlib/<triple>`.
///
/// Without `rust-src`, the compiler uses `/rustc/<commit>/library`. With it, it uses the installed
/// files. An installation under `root` could change with the workspace, so it does not count.
///
/// Empty if the compiler of the toolchain does not report its commit. Fails only after a signal.
fn standard_library(host: &Path, root: &Path) -> io::Result<Vec<PathBuf>> {
    let Some(sysroot) = host.ancestors().nth(3) else {
        return Ok(Vec::new());
    };
    let version = process::output(Command::new(sysroot.join("bin/rustc")).arg("-vV"));
    process::check()?;
    let Some(version) = version.ok().filter(|version| version.status.success()) else {
        return Ok(Vec::new());
    };
    let text = String::from_utf8_lossy(&version.stdout);
    let Some(commit) = text
        .lines()
        .find_map(|line| line.strip_prefix("commit-hash: "))
        // Some distributions build a compiler that reports `unknown`.
        .filter(|commit| commit.len() == 40 && commit.bytes().all(|b| b.is_ascii_hexdigit()))
    else {
        return Ok(Vec::new());
    };
    let mut directories = vec![Path::new("/rustc").join(commit).join("library")];
    let installed = sysroot.join("lib/rustlib/src/rust/library");
    if let Ok(real) = installed.canonicalize()
        && !real.starts_with(root)
    {
        directories.extend([installed, real]);
    }
    Ok(directories)
}

/// Compares whole components. A path with `..` could lead out of the directory.
fn is_below(path: &Path, directories: &[PathBuf]) -> bool {
    !path.components().any(|part| part == Component::ParentDir)
        && directories.iter().any(|dir| path.starts_with(dir))
}

fn unusable(output: &Output) -> AttemptCoverage {
    AttemptCoverage::Unusable(stderr(output))
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).trim().to_owned()
}

/// The lines after the heading, each a hexadecimal build ID.
fn binary_ids(text: &str) -> BTreeSet<String> {
    text.lines()
        .skip_while(|line| !line.starts_with("Binary IDs:"))
        .skip(1)
        .map(|line| line.trim().to_owned())
        .filter(|line| !line.is_empty())
        .collect()
}

fn build_id(path: &Path) -> io::Result<String> {
    let error = |reason: String| io::Error::other(format!("{}: {reason}", path.display()));
    let cache = ReadCache::new(File::open(path)?);
    let file = object::File::parse(&cache).map_err(|e| error(e.to_string()))?;
    let id = file.build_id().map_err(|e| error(e.to_string()))?;
    let id = id.ok_or_else(|| {
        error("no build ID. Link with `-C link-arg=-Wl,--build-id` to collect coverage".into())
    })?;
    Ok(id.iter().map(|byte| format!("{byte:02x}")).collect())
}

impl Source {
    fn read(path: &Path, root: &Path) -> io::Result<Self> {
        let bytes = fs::read(path)?;
        // rustc leaves a byte order mark out of the first line's columns.
        let start = if bytes.starts_with(b"\xef\xbb\xbf") {
            3
        } else {
            0
        };
        let newlines = bytes.iter().enumerate().filter(|(_, byte)| **byte == b'\n');
        Ok(Self {
            line_starts: std::iter::once(start)
                .chain(newlines.map(|(index, _)| index + 1))
                .collect(),
            end: bytes.len(),
            items: path
                .strip_prefix(root)
                .ok()
                .and_then(SourcePath::new)
                .map(|path| RustSource::parse(path, &bytes)),
        })
    }

    /// Lines and byte columns count from 1. The end is exclusive.
    fn range(&self, start: (usize, usize), end: (usize, usize)) -> Range<usize> {
        let offset = |(line, column): (usize, usize)| {
            let line = self.line_starts.get(line.wrapping_sub(1));
            line.map_or(self.end, |line| {
                (line + column.saturating_sub(1)).min(self.end)
            })
        };
        let start = offset(start);
        start..offset(end).max(start + 1)
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;
    use std::sync::atomic::{AtomicBool, Ordering};

    use rustix::fs::{CWD, RenameFlags, renameat_with};

    use super::*;

    struct Failing;

    impl Read for Failing {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("failed"))
        }
    }

    impl Write for Failing {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::Error::other("failed"))
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    // @mara verifies REQ-PROFILE-RECOVERY
    #[test]
    fn only_a_copy_that_cannot_be_written_stops_the_collection() {
        let mut copy = Vec::new();
        // The profile fails after its first bytes. What was copied is not a profile.
        let lost = copy_profile(&mut b"start".chain(Failing), &mut copy).unwrap();
        assert_eq!(lost.unwrap_err().to_string(), "failed");
        assert_eq!(
            copy_profile(&mut &b"whole"[..], &mut copy)
                .unwrap()
                .unwrap(),
            5
        );
        assert_eq!(copy_profile(&mut &b""[..], &mut copy).unwrap().unwrap(), 0);
        assert!(copy_profile(&mut &b"whole"[..], &mut Failing).is_err());
    }

    // @mara verifies ADR-PROFILE-CHECKS
    #[test]
    fn a_profile_replaced_during_the_check_leaves_the_new_target_alone() {
        let scratch = tempfile::tempdir().unwrap();
        let [private, staged, other] =
            ["private", "staged", "other"].map(|name| scratch.path().join(name));
        let unreadable = || fs::Permissions::from_mode(0o0);
        fs::write(&private, "private").unwrap();
        fs::set_permissions(&private, unreadable()).unwrap();
        fs::create_dir(&staged).unwrap();
        let directory = File::open(&staged).unwrap();
        let owner = Some(directory.metadata().unwrap().uid());
        let profile = staged.join("child.profraw");
        let owned = File::create(&profile).unwrap();
        symlink(&private, &other).unwrap();

        let done = AtomicBool::new(false);
        std::thread::scope(|scope| {
            // Stands in for a child that outlives its test.
            scope.spawn(|| {
                while !done.load(Ordering::Relaxed) {
                    renameat_with(CWD, &other, CWD, &profile, RenameFlags::EXCHANGE).unwrap();
                }
            });
            for _ in 0..20_000 {
                owned.set_permissions(unreadable()).unwrap();
                // Which of the two files it finds is up to the race.
                let _ = open_profile(&directory, "child.profraw".as_ref(), owner);
                if private.metadata().unwrap().permissions().mode() & 0o777 != 0 {
                    break;
                }
            }
            done.store(true, Ordering::Relaxed);
        });
        let mode = private.metadata().unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0);
    }
}
