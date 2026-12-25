//! Maps LLVM profiles to the Rust items and programs that one attempt ran.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io;
use std::ops::Range;
use std::os::fd::AsRawFd as _;
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _, symlink};
use std::path::{Path, PathBuf};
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
    /// code and source paths rewritten by the compiler. Nothing tells which file ran.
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

/// Where LLVM's tools work on one attempt. It holds only names that Ripple chose. In the attempt
/// directory, a test could put links in their place.
struct Workspace {
    scratch: TempDir,
    /// The links from [`raw_name`] lead through this descriptor.
    _profiles: File,
}

const MERGED: &str = "merged.profdata";

/// The link to a staged profile, by its position.
///
/// LLVM's input list has no quoting. It skips a line that starts with `#`, trims spaces, and takes
/// the text before a comma for a weight. A test can choose any name for a profile.
fn raw_name(index: usize) -> String {
    format!("{index}.profraw")
}

impl Workspace {
    // @mara implements ADR-PROFILE-CHECKS
    fn create(session: &Session, directory: File, profiles: &[OsString]) -> io::Result<Self> {
        let scratch = tempfile::tempdir_in(session.directory())?;
        // `/proc/self` would name LLVM's process, which does not inherit the descriptor.
        let target = format!("/proc/{}/fd/{}", std::process::id(), directory.as_raw_fd());
        for (index, profile) in profiles.iter().enumerate() {
            let link = scratch.path().join(raw_name(index));
            symlink(Path::new(&target).join(profile), link)?;
        }
        Ok(Self {
            scratch,
            _profiles: directory,
        })
    }

    fn command(&self, tool: &Path) -> Command {
        let mut command = Command::new(tool);
        command.current_dir(self.scratch.path());
        command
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
        let tools = platforms
            .host
            .libdir
            .path
            .as_deref()
            .and_then(Path::parent)
            .ok_or_else(|| io::Error::other("nextest could not locate the Rust toolchain"))?
            .join("bin");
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
                let test = &attempt.test;
                let target = &suite.binaries()[&test.binary].name;
                let function = format!("{}::{}", target.replace('-', "_"), test.name);
                let coverage = self.attempt(session, &test.binary, &function, profiles)?;
                mapped.push((attempt.clone(), coverage));
            }
        };
        let workers = std::thread::available_parallelism()?.get();
        std::thread::scope(|scope| {
            let workers: Vec<_> = (0..workers.min(attempts.len()))
                .map(|_| scope.spawn(work))
                .collect();
            let mut mapped = BTreeMap::new();
            for worker in workers {
                let result: io::Result<Vec<_>> = worker.join().expect("a worker panicked");
                mapped.extend(result?);
            }
            Ok(mapped)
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
    ) -> io::Result<AttemptCoverage> {
        let directory = match session.open(attempt) {
            Ok(directory) => directory,
            Err(error) => {
                let reason = format!("the directory for its profiles is unusable: {error}");
                return Ok(AttemptCoverage::Unusable(reason));
            }
        };
        let Staged { profiles, mut lost } = Staged::read(&directory)?;
        if directory.metadata()?.ino() != attempt.inode {
            lost = Some("the directory for its profiles was replaced".to_owned());
        }
        let mut lost = match (lost, profiles.is_empty()) {
            (None, true) => return Ok(AttemptCoverage::Missing),
            (Some(reason), true) => return Ok(AttemptCoverage::Unusable(reason)),
            (lost, false) => lost,
        };
        let workspace = Workspace::create(session, directory, &profiles)?;
        let all: Vec<_> = (0..profiles.len()).map(raw_name).collect();
        let mut merged = self.merge(&workspace, &all, MERGED)?;
        if !merged.status.success() {
            // One bad profile fails the merge of all of them.
            let (usable, reason) = self.check_each(&workspace, &profiles)?;
            if usable.is_empty() {
                return Ok(unusable(&merged));
            }
            lost = Some(reason);
            merged = self.merge(&workspace, &usable, MERGED)?;
        }
        if !merged.status.success() {
            return Ok(unusable(&merged));
        }
        let shown = self.binary_ids(&workspace, MERGED)?;
        if !shown.status.success() {
            return Ok(unusable(&shown));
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
        let mut missed_test = false;
        if !objects.is_empty() {
            let mut export = workspace.command(&self.cov);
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
            let exported = export.output()?;
            if !exported.status.success() {
                return Ok(unusable(&exported));
            }
            let export: Export = serde_json::from_slice(&exported.stdout)?;
            missed_test = export.missed_test(function);
            self.add_hits(&mut coverage, &export);
        }

        let known: BTreeSet<_> = self.objects.iter().map(|object| &object.build_id).collect();
        let reason = if let Some(lost) = lost {
            lost
        } else if ids.iter().any(|id| !known.contains(id)) {
            "a program outside the instrumented build also wrote a profile".to_owned()
        } else if !self.has_test_profile(
            &workspace,
            binary,
            attempt.test_pid,
            &profiles,
            &objects,
        )? {
            "the test process left no profile".to_owned()
        } else if missed_test {
            format!("the profile contains a zero count for test function {function}")
        } else {
            return Ok(AttemptCoverage::Recorded(coverage));
        };
        Ok(AttemptCoverage::Incomplete {
            known: coverage,
            reason,
        })
    }

    fn merge(&self, workspace: &Workspace, inputs: &[String], to: &str) -> io::Result<Output> {
        // A test can start more children than one command line can name.
        let list = "inputs";
        fs::write(workspace.scratch.path().join(list), inputs.join("\n"))?;
        workspace
            .command(&self.profdata)
            .args(["merge", "--sparse", "--input-files", list, "-o", to])
            .output()
    }

    fn binary_ids(&self, workspace: &Workspace, profile: &str) -> io::Result<Output> {
        workspace
            .command(&self.profdata)
            .args(["show", "--binary-ids", profile])
            .output()
    }

    /// Convert each profile alone after a failed merge. Returns the files that LLVM wrote, which
    /// no test process can change any more, and why hits are lost.
    ///
    /// If every profile now passes, one changed since the merge. Some process was still running,
    /// and nothing shows that it has finished writing. Hits may still be missing.
    // @mara implements ADR-PROFILE-CHECKS
    fn check_each(
        &self,
        workspace: &Workspace,
        profiles: &[OsString],
    ) -> io::Result<(Vec<String>, String)> {
        let mut usable = Vec::new();
        let mut bad = None;
        for (index, profile) in profiles.iter().enumerate() {
            let converted = format!("{index}.profdata");
            let checked = self.merge(workspace, &[raw_name(index)], &converted)?;
            if checked.status.success() {
                usable.push(converted);
            } else {
                bad.get_or_insert_with(|| {
                    format!("LLVM could not read {profile:?}: {}", stderr(&checked))
                });
            }
        }
        let changed = || "a profile changed while Ripple read it".to_owned();
        Ok((usable, bad.unwrap_or_else(changed)))
    }

    /// A child can run the same binary. A test can also replace itself with another
    /// program. Both the PID and the build ID must identify the same profile.
    fn has_test_profile(
        &self,
        workspace: &Workspace,
        binary: &TestBinaryId,
        test_pid: u32,
        profiles: &[OsString],
        objects: &[&Object],
    ) -> io::Result<bool> {
        let test = ArtifactId::Test(binary.clone());
        let Some(object) = objects.iter().find(|o| o.program.as_ref() == Some(&test)) else {
            return Ok(false);
        };
        let prefix = format!("{}-", test_pid);
        let from_test = |file: &OsString| file.as_encoded_bytes().starts_with(prefix.as_bytes());
        // If only one PID wrote profiles, the merged build IDs already prove the match.
        if profiles.iter().all(from_test) {
            return Ok(true);
        }
        for (index, _) in profiles
            .iter()
            .enumerate()
            .filter(|(_, file)| from_test(file))
        {
            let shown = self.binary_ids(workspace, &raw_name(index))?;
            if shown.status.success()
                && binary_ids(&String::from_utf8_lossy(&shown.stdout)).contains(&object.build_id)
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn add_hits(&self, coverage: &mut Coverage, export: &Export) {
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
                    coverage.unresolved.insert(path.clone());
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
    }
}

/// The profiles that one attempt left, as far as the file system can tell.
struct Staged {
    /// Regular files with content that this process can read.
    profiles: Vec<OsString>,
    /// Why at least one other profile holds no hits.
    lost: Option<String>,
}

impl Staged {
    fn read(directory: &File) -> io::Result<Self> {
        let owner = directory.metadata()?.uid();
        let mut staged = Self {
            profiles: Vec::new(),
            lost: None,
        };
        for entry in fs::read_dir(descriptor_path(directory))? {
            let name = entry?.file_name();
            // `Path::extension` finds none in a file named `.profraw`.
            if !name.as_encoded_bytes().ends_with(b".profraw") {
                continue;
            }
            match make_readable(directory, &name, owner) {
                Ok(0) => staged.lost = Some("a process left an empty profile".to_owned()),
                Ok(_) => staged.profiles.push(name),
                Err(error) => staged.lost = Some(format!("a profile is unreadable: {error}")),
            }
        }
        Ok(staged)
    }
}

/// Returns the size of the profile. LLVM's tools can crash on a file that they cannot open.
///
/// A child with a restrictive umask leaves a profile without read permission. Only a regular
/// file of `owner` with a single name belongs to Ripple. A link can lead to a user's file.
///
/// A child that outlives its test can replace the file at any time. One descriptor therefore
/// serves for the checks and the change. `O_PATH` opens a file without read permission.
// @mara implements REQ-PROFILE-RECOVERY
// @mara implements ADR-PROFILE-CHECKS
fn make_readable(directory: &File, name: &OsStr, owner: u32) -> io::Result<u64> {
    let flags = OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let file = File::from(openat(directory, name, flags, Mode::empty())?);
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(io::Error::other("not a regular file"));
    }
    let path = descriptor_path(&file);
    if let Err(error) = File::open(&path) {
        let owned = metadata.uid() == owner && metadata.nlink() == 1;
        if error.kind() != io::ErrorKind::PermissionDenied || !owned {
            return Err(error);
        }
        let mut permissions = metadata.permissions();
        permissions.set_mode(permissions.mode() | 0o400);
        fs::set_permissions(&path, permissions)?;
        File::open(&path)?;
    }
    Ok(metadata.len())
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
    use std::sync::atomic::{AtomicBool, Ordering};

    use rustix::fs::{CWD, RenameFlags, renameat_with};

    use super::*;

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
                Staged::read(&directory).unwrap();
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
