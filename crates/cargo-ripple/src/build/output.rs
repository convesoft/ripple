//! What one instrumented build produced and which local files it read.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::io::{self, BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use serde::Deserialize;

use super::config::Package;
use super::{ArtifactId, BuildArtifact, BuildConfig};
use crate::interrupt;
use crate::nextest::TestBinaryId;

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
        let mut child = interrupt::spawn(command.args(args).stdout(Stdio::piped()))?;
        let stdout = child.stdout.take().expect("standard output is piped");
        let artifacts = read_artifacts(BufReader::new(stdout));
        let status = child.wait()?;
        if !status.success() {
            return Err(io::Error::other(format!(
                "the instrumented build failed ({status})"
            )));
        }
        self.output(artifacts?)
    }

    fn output(&self, artifacts: Vec<Artifact>) -> io::Result<BuildOutput> {
        let mut local_targets = BTreeSet::new();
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
                local_targets.insert(artifact.target.src_path.canonicalize()?);
            }
            if let Some(path) = &artifact.executable {
                output.artifacts.push(BuildArtifact {
                    id: artifact_id(&artifact, package),
                    path: path.clone(),
                });
            }
        }
        output.sources = self.sources(local_targets)?;
        Ok(output)
    }

    /// Collect the inputs rustc recorded for these targets, including files from `include!`.
    ///
    /// Cargo's messages do not say where these records are, and the layout varies by version.
    /// Match each record to a target by the crate root it lists.
    fn sources(&self, targets: BTreeSet<PathBuf>) -> io::Result<BTreeSet<PathBuf>> {
        let mut sources = BTreeSet::new();
        for file in dependency_files(&self.root)? {
            // rustc runs in the workspace root and gets absolute paths for other packages.
            // An older build in this directory can name a file that is gone.
            let inputs: Vec<PathBuf> = parse_dependencies(&std::fs::read(&file)?)
                .iter()
                .filter_map(|input| self.plan.workspace_root.join(input).canonicalize().ok())
                .collect();
            if inputs.iter().any(|input| targets.contains(input)) {
                sources.extend(inputs);
            }
        }
        if let Some(target) = targets.difference(&sources).next() {
            return Err(io::Error::other(format!(
                "the build recorded no inputs for {}",
                target.display()
            )));
        }
        for dir in self.output_dirs.iter().filter(|dir| dir.exists()) {
            let dir = dir.canonicalize()?;
            sources.retain(|source| !source.starts_with(&dir));
        }
        Ok(sources)
    }
}

/// Read to the end even after an invalid artifact. Cargo fails if the pipe closes early.
fn read_artifacts(messages: impl BufRead) -> io::Result<Vec<Artifact>> {
    let mut artifacts = Ok(Vec::new());
    for line in messages.split(b'\n') {
        let line = line?;
        // Procedural macros can print anything to the same stream, including other JSON.
        let is_artifact = line.starts_with(b"{")
            && serde_json::from_slice::<Message>(&line)
                .is_ok_and(|message| message.reason == "compiler-artifact");
        if is_artifact && let Ok(found) = &mut artifacts {
            match serde_json::from_slice(&line) {
                Ok(artifact) => found.push(artifact),
                Err(error) => artifacts = Err(error.into()),
            }
        }
    }
    artifacts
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
    fn an_invalid_artifact_is_an_error_after_the_stream_ends() {
        let mut messages: &[u8] =
            b"{}\n{\"reason\":\"compiler-artifact\"}\n{\"reason\":\"build-finished\"}\n";
        assert!(read_artifacts(&mut messages).is_err());
        assert!(messages.is_empty());
    }
}
