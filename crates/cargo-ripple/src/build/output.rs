//! What one instrumented build produced and which local files it read.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use serde::Deserialize;

use super::config::Package;
use super::wrapper::{UNIT_EXTENSION, Unit, is_under};
use super::{ArtifactId, BuildArtifact, BuildConfig};
use crate::items::rust::can_invoke_macros;
use crate::nextest::{TestBinaryId, read_table};
use crate::process;

#[derive(Clone, Debug, Default)]
pub struct BuildOutput {
    /// Test binaries, workspace executables and examples.
    pub artifacts: Vec<BuildArtifact>,
    /// Instrumented dynamic libraries and procedural macros. Each has its own coverage map.
    pub shared_libraries: Vec<PathBuf>,
    /// Canonical paths of the files compiled into local crates. Generated files in output
    /// directories are absent. Canonicalize paths from LLVM before looking them up. If this
    /// directory also holds a build with other features, that build's inputs are included.
    pub sources: BTreeSet<PathBuf>,
    /// Whether every compiler named each local source by its own path, and an edit to any of them
    /// selects the package that compiles it. This looks at each file alone. `sources` can still
    /// name one outside the item root or one that no baseline holds. Also `false` if the build does
    /// not show it.
    pub traceable: bool,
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

impl BuildConfig {
    /// Build the tests and executables with `cargo test --no-run`. Pass Cargo's options for
    /// packages, features, targets and profiles. Compiler messages go to standard error.
    // @mara implements REQ-INSTRUMENTATION
    pub fn build<S: AsRef<OsStr>>(
        &self,
        args: impl IntoIterator<Item = S>,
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
        self.output(read_artifacts(&output.stdout)?)
    }

    fn output(&self, artifacts: Vec<Artifact>) -> io::Result<BuildOutput> {
        let mut local_targets = BTreeMap::<_, BTreeSet<_>>::new();
        let mut output = BuildOutput::default();
        for artifact in artifacts {
            let package = self.packages.get(&artifact.package_id).ok_or_else(|| {
                io::Error::other(format!(
                    "Cargo built {}, which its metadata does not list",
                    artifact.package_id
                ))
            })?;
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
                let target = artifact.target.src_path.canonicalize()?;
                let packages = local_targets.entry(target).or_default();
                packages.insert(package.dir.canonicalize()?);
            }
            if let Some(path) = &artifact.executable {
                output.artifacts.push(BuildArtifact {
                    id: artifact_id(&artifact, package),
                    path: path.clone(),
                });
            }
        }
        (output.sources, output.traceable) = self.sources(&local_targets)?;
        Ok(output)
    }

    /// Collect the inputs rustc recorded for these targets, including files from `include!`. Each
    /// target comes with the directories of its packages. Also returns [`BuildOutput::traceable`].
    ///
    /// Cargo's messages do not say where these records are, and the layout varies by version.
    /// Match each record to a target by the crate root it lists.
    fn sources(
        &self,
        targets: &BTreeMap<PathBuf, BTreeSet<PathBuf>>,
    ) -> io::Result<(BTreeSet<PathBuf>, bool)> {
        let existing = self.output_dirs.iter().filter(|dir| dir.exists());
        let output_dirs: Vec<_> = existing
            .map(|dir| dir.canonicalize())
            .collect::<io::Result<_>>()?;
        let own = self.root.canonicalize()?;
        let mut sources = BTreeSet::new();
        let mut traceable = true;
        // The targets whose compilation the wrapper saw.
        let mut seen = BTreeSet::new();
        for file in dependency_files(&self.root)? {
            // rustc runs in the workspace root and gets absolute paths for other packages.
            // An older build in this directory can name a file that is gone.
            let inputs: Vec<PathBuf> = parse_dependencies(&std::fs::read(&file)?)
                .iter()
                .filter_map(|input| self.plan.workspace_root.join(input).canonicalize().ok())
                .collect();
            if !inputs.iter().any(|input| targets.contains_key(input)) {
                continue;
            }
            // Cargo writes such files too, without a unit.
            if let Some((package, renames_paths)) = unit(&file)? {
                traceable &= !renames_paths;
                for input in &inputs {
                    if targets
                        .get(input)
                        .is_some_and(|packages| packages.contains(&package))
                    {
                        seen.insert((input.clone(), package.clone()));
                    }
                    // What a build script generated follows from its own inputs. No edit to another
                    // file in an output directory is sure to be noticed.
                    traceable &= input.starts_with(&own)
                        || !is_under(input, &output_dirs) && selects(input, &package);
                }
            }
            sources.extend(inputs);
        }
        if let Some(target) = targets.keys().find(|target| !sources.contains(*target)) {
            return Err(io::Error::other(format!(
                "the build recorded no inputs for {}",
                target.display()
            )));
        }
        traceable &= seen.len() == targets.values().map(BTreeSet::len).sum::<usize>();
        sources.retain(|source| !is_under(source, &output_dirs));
        Ok((sources, traceable))
    }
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

/// Whether an edit outside every function of `source` selects `package`. It selects the package
/// whose directory is nearest above the file, and the full suite if there is none. In a file that
/// is no `.rs` file, Ripple sees no functions, and the edit can select only the tests with hits.
// @mara implements ADR-BASELINE-VALUE
fn selects(source: &Path, package: &Path) -> bool {
    if source.extension() != Some(OsStr::new("rs")) {
        match std::fs::read(source) {
            // rustc accepts no other encoding.
            Ok(bytes) if !std::str::from_utf8(&bytes).is_ok_and(can_invoke_macros) => {}
            _ => return false,
        }
    }
    for directory in source.ancestors().skip(1) {
        if directory == package {
            return true;
        }
        let manifest = directory.join("Cargo.toml");
        let is_package = |table: toml::Table| {
            ["package", "project"]
                .iter()
                .any(|key| table.contains_key(*key))
        };
        if manifest.exists() && read_table(&manifest).map_or(true, is_package) {
            return false;
        }
    }
    true
}

fn read_artifacts(messages: &[u8]) -> io::Result<Vec<Artifact>> {
    let mut artifacts = Vec::new();
    for line in messages.split(|byte| *byte == b'\n') {
        // Procedural macros can print anything to the same stream, including other JSON.
        let is_artifact = line.starts_with(b"{")
            && serde_json::from_slice::<Message>(line)
                .is_ok_and(|message| message.reason == "compiler-artifact");
        if is_artifact {
            artifacts.push(serde_json::from_slice(line)?);
        }
    }
    Ok(artifacts)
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

/// Read the prerequisites of the first rule. A backslash escapes a space in a path.
fn parse_dependencies(content: &[u8]) -> Vec<String> {
    let content = String::from_utf8_lossy(content);
    let Some((_, files)) = content.lines().find_map(|line| line.split_once(": ")) else {
        return Vec::new();
    };
    files
        .replace("\\ ", "\0")
        .split_whitespace()
        .map(|file| file.replace('\0', " "))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::read_artifacts;

    #[test]
    fn an_invalid_artifact_is_an_error() {
        assert!(read_artifacts(b"{}\n{\"reason\":\"build-finished\"}\n").is_ok());
        assert!(read_artifacts(b"{\"reason\":\"compiler-artifact\"}\n").is_err());
    }
}
