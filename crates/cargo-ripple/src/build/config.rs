//! Decides which crates to instrument and isolates the build that contains them.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::{OsStr, OsString};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde::Deserialize;

use super::wrapper::{LINK_NAME, PLAN_NAME, PLAN_VERSION, Plan};
use crate::PackageName;

/// Where and how the user would run Cargo.
#[derive(Clone, Debug)]
pub struct BuildOptions {
    /// Cargo reads its configuration from here and the parent directories.
    pub directory: PathBuf,
    /// The complete environment for Cargo, usually `std::env::vars_os()`.
    pub environment: BTreeMap<OsString, OsString>,
    pub manifest_path: Option<PathBuf>,
    /// Options that every Cargo command accepts, such as `--config` and `--offline`.
    pub global_args: Vec<OsString>,
    /// The `cargo-ripple` executable, which also serves as the compiler wrapper.
    pub ripple: PathBuf,
}

/// An instrumented build with its own target and build directories.
#[derive(Debug)]
pub struct BuildConfig {
    options: BuildOptions,
    pub(super) root: PathBuf,
    pub(super) plan: Plan,
    /// By Cargo package ID.
    pub(super) packages: HashMap<String, Package>,
    /// Ordinary output directories. The first also contains this build.
    pub(super) output_dirs: Vec<PathBuf>,
}

#[derive(Debug)]
pub(super) struct Package {
    pub name: PackageName,
    pub dir: PathBuf,
}

#[derive(Deserialize)]
struct Metadata {
    packages: Vec<MetadataPackage>,
    resolve: Resolve,
    workspace_root: PathBuf,
    target_directory: PathBuf,
    /// Absent before Cargo 1.91.
    build_directory: Option<PathBuf>,
}

#[derive(Deserialize)]
struct MetadataPackage {
    id: String,
    name: String,
    source: Option<String>,
    manifest_path: PathBuf,
}

#[derive(Deserialize)]
struct Resolve {
    nodes: Vec<Node>,
}

#[derive(Deserialize)]
struct Node {
    id: String,
    dependencies: Vec<String>,
}

impl BuildConfig {
    /// Read the dependency graph and set up the build directory. Nothing is compiled.
    ///
    /// Each distinct plan gets its own directory. Cargo cannot see a change in the wrapper's
    /// choices and would otherwise reuse crates built under the previous plan.
    // @mara implements REQ-INSTRUMENTATION
    pub fn prepare(mut options: BuildOptions) -> io::Result<Self> {
        options.directory = options.directory.canonicalize()?;
        options.ripple = options.ripple.canonicalize()?;

        // All features and platforms, so the graph covers whatever the build enables.
        let mut command = options.cargo(["metadata", "--format-version=1", "--all-features"]);
        options.add_project_args(&mut command);
        let metadata: Metadata = serde_json::from_slice(&run("cargo metadata", command)?.stdout)?;

        let external_roots = external_roots(&options)?;
        let plan = Plan {
            version: PLAN_VERSION,
            instrumented_externals: instrumented_externals(&metadata, &external_roots),
            workspace_root: metadata.workspace_root,
            external_roots,
            user_wrapper: user_wrapper(&options)?,
        };
        let content = serde_json::to_vec_pretty(&plan)?;
        let mut hasher = DefaultHasher::new();
        content.hash(&mut hasher);
        let root = metadata
            .target_directory
            .join("ripple")
            .join(format!("build-{:016x}", hasher.finish()));
        install(&root, &content, &options.ripple)?;

        Ok(Self {
            options,
            root,
            plan,
            packages: metadata
                .packages
                .into_iter()
                .map(|package| {
                    let dir = package_dir(&package.manifest_path).to_owned();
                    let name = PackageName(package.name);
                    (package.id, Package { name, dir })
                })
                .collect(),
            output_dirs: [Some(metadata.target_directory), metadata.build_directory]
                .into_iter()
                .flatten()
                .collect(),
        })
    }

    /// Start a Cargo command, such as `["test", "--no-run"]` or `["nextest", "run"]`, that uses
    /// this build. The command already contains the project options and the target directory.
    ///
    /// Test processes inherit `RUSTC_WRAPPER`, which only instruments this build, and an
    /// `LLVM_PROFILE_FILE` that discards profiles. A target runner must replace the latter.
    pub fn command<S: AsRef<OsStr>>(&self, subcommand: impl IntoIterator<Item = S>) -> Command {
        let mut command = self.options.cargo(subcommand);
        self.options.add_project_args(&mut command);
        // Pass the directories as arguments. Tests that run Cargo would inherit variables.
        let mut build_dir = OsString::from("build.build-dir=");
        build_dir.push(toml_string(&self.root.join("build")));
        command
            .arg("--target-dir")
            .arg(self.root.join("target"))
            .arg("--config")
            .arg(build_dir)
            .env("RUSTC_WRAPPER", self.root.join(LINK_NAME))
            // Instrumented build scripts and procedural macros run during the build. By default
            // they would write profiles into the source tree.
            .env("LLVM_PROFILE_FILE", "/dev/null");
        command
    }
}

impl BuildOptions {
    fn cargo<S: AsRef<OsStr>>(&self, args: impl IntoIterator<Item = S>) -> Command {
        let cargo = self.environment.get(OsStr::new("CARGO"));
        let mut command = Command::new(cargo.map_or(OsStr::new("cargo"), |cargo| cargo));
        command
            .args(args)
            .current_dir(&self.directory)
            .env_clear()
            .envs(&self.environment);
        command
    }

    fn add_project_args(&self, command: &mut Command) {
        command.args(&self.global_args);
        if let Some(manifest) = &self.manifest_path {
            command.arg("--manifest-path").arg(manifest);
        }
    }

    fn variable(&self, name: &str) -> Option<&OsStr> {
        self.environment.get(OsStr::new(name)).map(|value| &**value)
    }
}

/// Registry and Git packages under Cargo's home that depend on local code, even indirectly.
fn instrumented_externals(metadata: &Metadata, external_roots: &[PathBuf]) -> BTreeSet<PathBuf> {
    let mut dependents: HashMap<&str, Vec<&str>> = HashMap::new();
    for node in &metadata.resolve.nodes {
        for dependency in &node.dependencies {
            dependents.entry(dependency).or_default().push(&node.id);
        }
    }
    let external = |package: &MetadataPackage| {
        external_roots
            .iter()
            .any(|root| package.manifest_path.starts_with(root))
    };
    // Cargo reports a registry source for vendored packages. Only the path tells them apart.
    let mut pending: Vec<&str> = metadata
        .packages
        .iter()
        .filter(|package| package.source.is_none() || !external(package))
        .map(|package| &*package.id)
        .collect();
    let mut reached = BTreeSet::new();
    while let Some(id) = pending.pop() {
        if reached.insert(id) {
            pending.extend(dependents.get(id).into_iter().flatten());
        }
    }
    metadata
        .packages
        .iter()
        .filter(|package| external(package) && reached.contains(&*package.id))
        .map(|package| package_dir(&package.manifest_path).to_owned())
        .collect()
}

fn package_dir(manifest: &Path) -> &Path {
    manifest.parent().unwrap_or(manifest)
}

fn external_roots(options: &BuildOptions) -> io::Result<Vec<PathBuf>> {
    let home = match (options.variable("CARGO_HOME"), options.variable("HOME")) {
        (Some(cargo_home), _) if !cargo_home.is_empty() => options.directory.join(cargo_home),
        (_, Some(home)) => Path::new(home).join(".cargo"),
        _ => {
            return Err(io::Error::other(
                "set CARGO_HOME or HOME to locate Cargo's cache",
            ));
        }
    };
    Ok(vec![home.join("registry/src"), home.join("git/checkouts")])
}

/// Find the wrapper Cargo would use without Ripple.
fn user_wrapper(options: &BuildOptions) -> io::Result<Option<PathBuf>> {
    // A name without a separator is looked up on `PATH`.
    let resolve = |value: &OsStr, base: &Path| {
        let has_separator = value.as_encoded_bytes().contains(&b'/');
        let program = if has_separator {
            base.join(value)
        } else {
            value.into()
        };
        (!value.is_empty()).then_some(program)
    };
    if let Some(value) = options.variable("RUSTC_WRAPPER") {
        return Ok(resolve(value, &options.directory));
    }

    // Only Cargo can apply its includes, merging and `--config` rules. `cargo config` is
    // unstable, so enable it for this process alone. If it disappears, fail here rather than
    // build without the user's wrapper.
    let config = |args: &[&str]| {
        let mut command = options.cargo(["-Zunstable-options", "config", "get"]);
        command.args(args).env("RUSTC_BOOTSTRAP", "1");
        // `cargo config` ignores this variable. It ranks just below the user's `--config`.
        if let Some(value) = options.variable("CARGO_BUILD_RUSTC_WRAPPER") {
            let mut setting = OsString::from("build.rustc-wrapper=");
            setting.push(toml_string(Path::new(value)));
            command.arg("--config").arg(setting);
        }
        command.args(&options.global_args);
        String::from_utf8(run("cargo config get", command)?.stdout).map_err(io::Error::other)
    };
    let all = config(&["--show-origin"])?;
    let Some(line) = all
        .lines()
        .find(|line| line.starts_with("build.rustc-wrapper = "))
    else {
        return Ok(None);
    };
    let value: String =
        serde_json::from_str(&config(&["build.rustc-wrapper", "--format=json-value"])?)?;
    // A path in `<base>/.cargo/config.toml` is relative to `<base>`.
    let base = line
        .rsplit_once(" # ")
        .map(|(_, origin)| Path::new(origin))
        .filter(|origin| origin.is_absolute())
        .and_then(|origin| origin.parent()?.parent())
        .unwrap_or(&options.directory);
    Ok(resolve(OsStr::new(&value), base))
}

/// JSON escapes are also valid in a TOML basic string.
fn toml_string(path: &Path) -> String {
    serde_json::Value::from(path.to_string_lossy()).to_string()
}

fn install(root: &Path, plan: &[u8], ripple: &Path) -> io::Result<()> {
    std::fs::create_dir_all(root)?;
    // Another process can be building here. Replace each file in one step.
    let staged = root.join(format!("staged-{}", std::process::id()));
    let plan_path = root.join(PLAN_NAME);
    if std::fs::read(&plan_path).ok().as_deref() != Some(plan) {
        std::fs::write(&staged, plan)?;
        std::fs::rename(&staged, plan_path)?;
    }
    let link = root.join(LINK_NAME);
    if std::fs::read_link(&link).ok().as_deref() != Some(ripple) {
        symlink(ripple, &staged)?;
        std::fs::rename(&staged, link)?;
    }
    Ok(())
}

fn run(name: &str, mut command: Command) -> io::Result<Output> {
    let output = command.output()?;
    if output.status.success() {
        return Ok(output);
    }
    // Formatting the command would also print the user's environment.
    Err(io::Error::other(format!(
        "{name} failed ({}): {}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    )))
}
