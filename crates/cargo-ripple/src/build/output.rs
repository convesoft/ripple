//! What one instrumented build produced and which local files it read.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::io;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use serde::Deserialize;
use serde::de::DeserializeOwned;

use super::config::Package;
use super::wrapper::{UNIT_EXTENSION, Unit, is_under};
use super::{ArtifactId, BuildArtifact, BuildConfig};
use crate::baseline::ScriptInputs;
use crate::config::follow;
use crate::items::rust::{can_invoke_macros, can_replace_standard_macros};
use crate::nextest::{TestBinaryId, read_table};
use crate::process;

#[derive(Clone, Debug, Default)]
pub struct BuildOutput {
    /// Test binaries, workspace executables and examples.
    pub artifacts: Vec<BuildArtifact>,
    /// Instrumented dynamic libraries and procedural macros. Each has its own coverage map.
    pub shared_libraries: Vec<PathBuf>,
    /// Canonical paths of the files compiled into local crates. Generated files are absent, which
    /// are those in output directories unless the caller of the build knows them as inputs.
    /// Canonicalize paths from LLVM before looking them up. If this directory also holds a build
    /// with other features, that build's inputs are included.
    pub sources: BTreeSet<PathBuf>,
    /// Each file that this build compiled, and each symbolic link on the way to one, with the
    /// canonical directories of the packages that compile it. A Rust file that is no link is
    /// absent if only the package nearest above it compiles it. Generated files are absent too. The
    /// parent directory of each path is canonical. The compiler lists the data of `include_str!`
    /// and `include_bytes!` in the same way as the source of `include!`.
    pub compiled_by: BTreeMap<PathBuf, BTreeSet<PathBuf>>,
    /// The compiled files behind each symbolic link in [`Self::compiled_by`].
    pub behind: BTreeMap<PathBuf, BTreeSet<PathBuf>>,
    /// Whether every compiler named each local source by its own path, and [`selects`] holds for each
    /// of them. Generated files are exempt from the second part.
    /// `sources` can still name a file outside the item root or one that no baseline holds. Also
    /// `false` if the build does not show it.
    pub traceable: bool,
    /// What the build scripts of the local packages read, by the canonical directory of the package.
    pub scripts: BTreeMap<PathBuf, ScriptInputs>,
    /// The environment variables that these scripts name with `rerun-if-env-changed`.
    pub script_variables: BTreeSet<String>,
}

#[derive(Deserialize)]
struct Message {
    reason: String,
}

#[derive(Deserialize)]
struct Artifact {
    package_id: String,
    target: Target,
    profile: Profile,
    filenames: Vec<PathBuf>,
    executable: Option<PathBuf>,
}

#[derive(Deserialize)]
struct Target {
    kind: Vec<String>,
    name: String,
    src_path: PathBuf,
}

#[derive(Deserialize)]
struct Profile {
    test: bool,
}

/// A build script that ran, now or in an earlier build that Cargo reuses.
#[derive(Deserialize)]
struct ScriptRun {
    package_id: String,
    out_dir: PathBuf,
}

/// What Cargo built from one target of a local package.
struct LocalArtifact {
    /// The canonical path of the crate root.
    target: PathBuf,
    /// The canonical directory.
    package: PathBuf,
    files: BTreeSet<FileId>,
    build_script: bool,
}

/// A dependency file of a local package.
struct Record {
    /// The canonical directory.
    package: PathBuf,
    /// The canonical path of each input that exists, with the path that the compiler named. Two
    /// names can lead to one file.
    inputs: Vec<(PathBuf, PathBuf)>,
    /// Whether it describes an artifact of this build.
    current: bool,
}

/// The device and inode. Cargo links some outputs of rustc to a second path.
type FileId = (u64, u64);

impl BuildConfig {
    /// Build the tests and executables with `cargo test --no-run`. Pass Cargo's options for
    /// packages, features, targets and profiles. Compiler messages go to standard error.
    // @mara implements REQ-INSTRUMENTATION
    pub fn build<S: AsRef<OsStr>>(
        &self,
        args: impl IntoIterator<Item = S>,
    ) -> io::Result<BuildOutput> {
        self.build_with(args, &|_| false)
    }

    /// As [`Self::build`]. `is_input` tells whether a path in an output directory is an input of the
    /// workspace, such as a file that Git tracks. The parent directory of the path is canonical.
    // @mara implements REQ-WORKSPACE-CHANGES
    pub(crate) fn build_with<S: AsRef<OsStr>>(
        &self,
        args: impl IntoIterator<Item = S>,
        is_input: &dyn Fn(&Path) -> bool,
    ) -> io::Result<BuildOutput> {
        let mut command = self.command([
            "test",
            "--no-run",
            "--message-format=json-render-diagnostics",
        ]);
        let command = command.args(args).stdout(Stdio::piped());
        let output = process::run(command, process::GRACE)?;
        if !output.status.success() {
            return Err(io::Error::other(format!(
                "the instrumented build failed ({})",
                output.status
            )));
        }
        self.output(&output.stdout, is_input)
    }

    /// Delete the outputs of every compilation that read a file through a symbolic link that can
    /// lead elsewhere now, and all those of `packages`, which are canonical directories. Cargo
    /// compares only the times of the files that links lead to, so it would reuse a binary if the
    /// new file is older. It compiles again what lacks an output. Call this while the build
    /// directory is reserved.
    // @mara implements ADR-COLLECTION-INPUTS
    pub(crate) fn discard_relinked(&self, packages: &BTreeSet<PathBuf>) -> io::Result<()> {
        for file in dependency_files(&self.root)? {
            let Some((package, _)) = unit(&file)? else {
                continue;
            };
            // The wrapper writes the unit right before the compiler starts.
            let started = file.with_extension(UNIT_EXTENSION).metadata()?;
            let started = (started.mtime(), started.mtime_nsec());
            let changed = |link: PathBuf| {
                let found = link.symlink_metadata();
                found.is_ok_and(|link| (link.ctime(), link.ctime_nsec()) >= started)
            };
            let record = Dependencies::parse(&std::fs::read(&file)?);
            let inputs = record.inputs.iter();
            let mut links =
                inputs.flat_map(|input| follow(&self.plan.workspace_root.join(input)).0);
            if !packages.contains(&package) && !links.any(changed) {
                continue;
            }
            for output in &record.outputs {
                // Without this record, a deletion that stops halfway would leave no trace.
                let Some(name) = output
                    .file_name()
                    .filter(|name| Some(*name) != file.file_name())
                else {
                    continue;
                };
                match std::fs::remove_file(file.with_file_name(name)) {
                    Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
                    _ => {}
                }
            }
        }
        Ok(())
    }

    fn output(&self, messages: &[u8], is_input: &dyn Fn(&Path) -> bool) -> io::Result<BuildOutput> {
        let mut local = Vec::new();
        let mut output = BuildOutput::default();
        for artifact in read_messages::<Artifact>(messages, "compiler-artifact")? {
            let package = self.package(&artifact.package_id)?;
            if self.plan.instruments(&package.dir) {
                output.shared_libraries.extend(
                    artifact
                        .filenames
                        .iter()
                        .filter(|file| {
                            file.extension() == Some(OsStr::new(std::env::consts::DLL_EXTENSION))
                        })
                        .cloned(),
                );
            }
            if package.local {
                local.push(LocalArtifact {
                    target: artifact.target.src_path.canonicalize()?,
                    package: package.dir.canonicalize()?,
                    files: file_ids(&artifact.filenames),
                    build_script: artifact
                        .target
                        .kind
                        .iter()
                        .any(|kind| kind == "custom-build"),
                });
            }
            if let Some(path) = &artifact.executable {
                output.artifacts.push(BuildArtifact {
                    id: artifact_id(&artifact, package),
                    path: path.clone(),
                });
            }
        }
        for run in read_messages::<ScriptRun>(messages, "build-script-executed")? {
            let package = self.package(&run.package_id)?;
            if package.local {
                let script = output.scripts.entry(package.dir.canonicalize()?);
                let variables = script.or_default().add(&run.out_dir, &package.dir)?;
                output.script_variables.extend(variables);
            }
        }
        self.add_sources(&local, is_input, &mut output)?;
        Ok(output)
    }

    fn package(&self, id: &str) -> io::Result<&Package> {
        let unknown = || format!("Cargo built {id}, which its metadata does not list");
        let package = self.packages.get(id);
        package.ok_or_else(|| io::Error::other(unknown()))
    }

    /// Collect the inputs rustc recorded for the targets of these artifacts, including files from
    /// `include!`. Also sets [`BuildOutput::compiled_by`] and [`BuildOutput::traceable`], and adds
    /// what the compiler read for the build scripts.
    ///
    /// Cargo's messages do not say where these records are, and the layout varies by version.
    /// Match each record to a target by the crate root it lists.
    // @mara implements ADR-CHANGE-EFFECTS
    fn add_sources(
        &self,
        artifacts: &[LocalArtifact],
        is_input: &dyn Fn(&Path) -> bool,
        output: &mut BuildOutput,
    ) -> io::Result<()> {
        let targets: BTreeSet<_> = artifacts.iter().map(|artifact| &artifact.target).collect();
        let existing = self.output_dirs.iter().filter(|dir| dir.exists());
        let output_dirs: Vec<_> = existing
            .map(|dir| dir.canonicalize())
            .collect::<io::Result<_>>()?;
        let is_output = |path: &Path| is_under(path, &output_dirs) && !is_input(path);
        let own = self.root.canonicalize()?;
        let mut sources = BTreeSet::new();
        let mut records = Vec::new();
        let mut traceable = true;
        // The artifacts whose own compilation the wrapper saw, by index.
        let mut seen = BTreeSet::new();
        for file in dependency_files(&self.root)? {
            // rustc runs in the workspace root and gets absolute paths for other packages.
            // An older build in this directory can name a file that is gone.
            let record = Dependencies::parse(&std::fs::read(&file)?);
            let named = record.inputs.iter();
            let named = named.map(|input| self.plan.workspace_root.join(input));
            let inputs: Vec<_> = named
                .filter_map(|path| Some((path.canonicalize().ok()?, path)))
                .collect();
            if !inputs.iter().any(|(input, _)| targets.contains(input)) {
                continue;
            }
            sources.extend(inputs.iter().map(|(input, _)| input.clone()));
            // Cargo writes such files too, without a unit.
            if let Some((package, renames_paths)) = unit(&file)? {
                traceable &= !renames_paths;
                let outputs = file_ids(&record.outputs);
                let mut current = false;
                for (index, artifact) in artifacts.iter().enumerate() {
                    if artifact.package == package && !artifact.files.is_disjoint(&outputs) {
                        seen.insert(index);
                        // A source without a known path could be anywhere.
                        traceable &= inputs.len() == record.inputs.len();
                        current = true;
                    }
                }
                for (input, _) in &inputs {
                    // What a build script generated follows from its own inputs. No edit to another
                    // output is sure to be noticed.
                    traceable &= match is_output(input) {
                        true => input.starts_with(&own),
                        false => selects(input, &package),
                    };
                }
                records.push(Record {
                    package,
                    inputs,
                    current,
                });
            }
        }
        if let Some(target) = targets.iter().find(|target| !sources.contains(**target)) {
            return Err(io::Error::other(format!(
                "the build recorded no inputs for {}",
                target.display()
            )));
        }
        traceable = traceable
            && seen.len() == artifacts.len()
            && !sources.iter().any(|source| replaces_macros(source));
        sources.retain(|source| !is_output(source));
        // Without a link to its artifact, any record of the target can be the one of this build.
        let unseen = artifacts.iter().enumerate();
        let unseen = unseen.filter(|(index, _)| !seen.contains(index));
        let unseen: Vec<_> = unseen.map(|(_, artifact)| artifact).collect();
        records.retain(|record| {
            let describes = |artifact: &&LocalArtifact| {
                let mut inputs = record.inputs.iter();
                artifact.package == record.package
                    && inputs.any(|(input, _)| *input == artifact.target)
            };
            record.current || unseen.iter().any(describes)
        });
        let mut compiled_by = BTreeMap::<_, BTreeSet<_>>::new();
        let mut behind = BTreeMap::<_, BTreeSet<_>>::new();
        for Record {
            package, inputs, ..
        } in records
        {
            let is_script = artifacts.iter().any(|artifact| {
                // The crate root comes first. A test can compile the same file as a module.
                let root = inputs.first().map(|(root, _)| root);
                artifact.build_script
                    && artifact.package == package
                    && root == Some(&artifact.target)
            });
            if is_script {
                let read = output.scripts.entry(package.clone()).or_default();
                let mut named = inputs.iter().map(|(_, named)| named.clone());
                read.roots.extend(named.next());
                read.modules.extend(named);
            }
            for (real, named) in inputs {
                if !sources.contains(&real) {
                    continue;
                }
                let mut paths = follow(&named).0;
                for link in &paths {
                    let files = behind.entry(link.clone()).or_default();
                    files.insert(real.clone());
                }
                paths.insert(real);
                paths.retain(|path| !is_output(path));
                for path in paths {
                    let packages = compiled_by.entry(path).or_default();
                    packages.insert(package.clone());
                }
            }
        }
        compiled_by.retain(|path, packages: &mut BTreeSet<_>| {
            let nearest = || nearest_package(path);
            !is_rust(path)
                || behind.contains_key(path)
                || packages.iter().any(|package| nearest() != Some(package))
        });
        output.sources = sources;
        output.compiled_by = compiled_by;
        output.behind = behind;
        output.traceable = traceable;
        Ok(())
    }
}

impl ScriptInputs {
    /// Add the paths that one run named, and return the environment variables. Cargo keeps the
    /// standard output of the script beside `out_dir`, in a place that depends on its version.
    // @mara implements ADR-CHANGE-EFFECTS
    // @mara implements ADR-CONTEXT-INPUTS
    fn add(&mut self, out_dir: &Path, package: &Path) -> io::Result<BTreeSet<String>> {
        let places = ["run/stdout", "output"].map(|name| out_dir.with_file_name(name));
        let file = places.iter().find(|file| file.exists()).ok_or_else(|| {
            io::Error::other(format!(
                "Cargo kept no output of the build script that wrote to {}",
                out_dir.display()
            ))
        })?;
        let printed = std::fs::read(file)?;
        // Cargo skips a line that is not UTF-8.
        let lines = printed.split(|byte| *byte == b'\n');
        let lines = lines.filter_map(|line| std::str::from_utf8(line).ok());
        let directives = lines.filter_map(|line| {
            let line = line.trim().strip_prefix("cargo:")?;
            line.strip_prefix(':').unwrap_or(line).split_once('=')
        });
        let mut names_nothing = true;
        let mut variables = BTreeSet::new();
        for (key, value) in directives {
            match key {
                "rerun-if-changed" => {
                    names_nothing = false;
                    self.named.insert(package.join(value));
                }
                // No variable has an empty name.
                "rerun-if-env-changed" if !value.is_empty() => {
                    variables.insert(value.to_owned());
                }
                _ => {}
            }
        }
        self.names_nothing |= names_nothing;
        Ok(variables)
    }
}

/// Whether Ripple parses the file.
pub(crate) fn is_rust(source: &Path) -> bool {
    source.extension() == Some(OsStr::new("rs"))
}

/// The package that a dependency file belongs to, and [`Unit::renames_paths`].
fn unit(dependencies: &Path) -> io::Result<Option<(PathBuf, bool)>> {
    let unit = match std::fs::read(dependencies.with_extension(UNIT_EXTENSION)) {
        Ok(unit) => serde_json::from_slice::<Unit>(&unit)?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    // An older build can name a package that is gone.
    let package = unit.package.and_then(|package| package.canonicalize().ok());
    Ok(package.map(|package| (package, unit.renames_paths)))
}

fn file_ids(files: &[PathBuf]) -> BTreeSet<FileId> {
    let metadata = files.iter().filter_map(|file| file.metadata().ok());
    metadata.map(|file| (file.dev(), file.ino())).collect()
}

/// Whether [`can_replace_standard_macros`] holds for a compiled file. The replacement can apply in
/// other files of the crate.
fn replaces_macros(source: &Path) -> bool {
    let bytes = std::fs::read(source).ok();
    let text = bytes.as_deref().and_then(|b| std::str::from_utf8(b).ok());
    text.and_then(can_replace_standard_macros)
        // Data from `include_bytes!` need not be Rust.
        .unwrap_or(is_rust(source))
}

/// Whether the place of `source` alone shows that an edit outside every function selects `package`.
/// Such an edit selects the package nearest above the file, and the full suite if there is none. In
/// a file that is no `.rs` file, Ripple sees no functions, and a path rule can decide for one
/// without hits.
// @mara implements ADR-BASELINE-VALUE
fn selects(source: &Path, package: &Path) -> bool {
    if !is_rust(source) {
        match std::fs::read(source) {
            // rustc accepts no other encoding.
            Ok(bytes) if !std::str::from_utf8(&bytes).is_ok_and(can_invoke_macros) => {}
            _ => return false,
        }
    }
    nearest_package(source).is_none_or(|nearest| nearest == package)
}

/// The directory of the package nearest above a file, whether it is local or not.
fn nearest_package(source: &Path) -> Option<&Path> {
    source.ancestors().skip(1).find(|directory| {
        let manifest = directory.join("Cargo.toml");
        let is_package = |table: toml::Table| {
            ["package", "project"]
                .iter()
                .any(|key| table.contains_key(*key))
        };
        manifest.exists() && read_table(&manifest).map_or(true, is_package)
    })
}

fn read_messages<T: DeserializeOwned>(messages: &[u8], reason: &str) -> io::Result<Vec<T>> {
    let mut found = Vec::new();
    for line in messages.split(|byte| *byte == b'\n') {
        // Procedural macros can print anything to the same stream, including other JSON.
        let matches = line.starts_with(b"{")
            && serde_json::from_slice::<Message>(line)
                .is_ok_and(|message| message.reason == reason);
        if matches {
            found.push(serde_json::from_slice(line)?);
        }
    }
    Ok(found)
}

fn artifact_id(artifact: &Artifact, package: &Package) -> ArtifactId {
    let target = &artifact.target;
    let kind = target.kind.first().map(String::as_str);
    if !artifact.profile.test {
        let (package, target) = (package.name.clone(), target.name.clone());
        return if kind == Some("example") {
            ArtifactId::Example { package, target }
        } else {
            ArtifactId::Executable { package, target }
        };
    }
    let name = &package.name.0;
    let nextest_id = match kind {
        Some("test") => format!("{name}::{}", target.name),
        Some(kind @ ("bin" | "example" | "bench")) => format!("{name}::{kind}/{}", target.name),
        _ => name.clone(),
    };
    ArtifactId::Test(TestBinaryId {
        package: package.name.clone(),
        nextest_id,
    })
}

fn dependency_files(root: &Path) -> io::Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    let mut pending = vec![root.to_owned()];
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            if entry.file_type()?.is_dir() {
                // The incremental cache is large and has no dependency files.
                if entry.file_name() != "incremental" {
                    pending.push(path);
                }
            } else if path.extension() == Some(OsStr::new("d")) {
                found.push(path);
            }
        }
    }
    Ok(found)
}

/// A dependency file. Each output of rustc has a rule with the same inputs.
struct Dependencies {
    outputs: Vec<PathBuf>,
    inputs: Vec<String>,
}

impl Dependencies {
    /// rustc separates paths with a space, writes a space in a path as `\ `, and escapes nothing
    /// else.
    fn parse(content: &[u8]) -> Self {
        let content = String::from_utf8_lossy(content);
        let rules = content.split('\n').filter(|line| !line.starts_with('#'));
        let rules: Vec<_> = rules.filter_map(|line| line.split_once(": ")).collect();
        let unescape = |path: &str| path.replace('\0', " ");
        let inputs = rules.first().map_or("", |(_, inputs)| inputs);
        let inputs = inputs.replace("\\ ", "\0");
        let inputs = inputs.split(' ').filter(|input| !input.is_empty());
        let outputs = rules.iter().map(|(output, _)| output.replace("\\ ", " "));
        Self {
            outputs: outputs.map(PathBuf::from).collect(),
            inputs: inputs.map(unescape).collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Artifact, ScriptInputs, read_messages};
    use std::path::{Path, PathBuf};

    #[test]
    fn an_invalid_artifact_is_an_error() {
        let read = |messages| read_messages::<Artifact>(messages, "compiler-artifact");
        assert!(read(b"{}\n{\"reason\":\"build-finished\"}\n").is_ok());
        assert!(read(b"{\"reason\":\"compiler-artifact\"}\n").is_err());
    }

    // @mara verifies ADR-CHANGE-EFFECTS
    #[test]
    fn the_output_of_a_script_is_read_as_cargo_reads_it() {
        let scratch = tempfile::tempdir().unwrap();
        let out_dir = scratch.path().join("out");
        let read = |place: &str, printed: &[u8]| {
            let file = scratch.path().join(place);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(&file, printed).unwrap();
            let mut script = ScriptInputs::default();
            let variables = script.add(&out_dir, Path::new("/ws/app")).unwrap();
            std::fs::remove_file(file).unwrap();
            (script, variables)
        };
        let printed = b"  cargo:rerun-if-changed=a b.txt \n\xff\ncargo::rerun-if-changed=/x=y\n\
                        rerun-if-changed=no\ncargo:rerun-if-changed-too=no\n\
                        cargo:rerun-if-env-changed=A \ncargo::rerun-if-env-changed=B\n\
                        cargo::rerun-if-env-changed=\nrerun-if-env-changed=no\n";
        for place in ["output", "run/stdout"] {
            let (script, variables) = read(place, printed);
            let named = ["/ws/app/a b.txt", "/x=y"].map(PathBuf::from);
            assert_eq!(script.named, named.into());
            assert!(!script.names_nothing);
            assert_eq!(variables, ["A", "B"].map(String::from).into());
        }
        let (script, _) = read("output", b"cargo::rerun-if-env-changed=KEY\n");
        assert!(script.names_nothing);

        let missing = ScriptInputs::default().add(&out_dir, Path::new("/ws/app"));
        assert!(missing.is_err());
    }
}
