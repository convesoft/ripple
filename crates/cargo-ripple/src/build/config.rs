//! Decides which crates to instrument and isolates the build that contains them.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::{OsStr, OsString};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Deserialize;

use super::wrapper::{LINK_NAME, PLAN_NAME, PLAN_VERSION, Plan, is_under};
use crate::PackageName;
use crate::nextest::{Nextest, joined, origin_base, run};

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
    /// Whether a variable has a value that is not UTF-8. Cargo takes it for unset and would reuse
    /// what a script made from another value, so [`Self::reserve`] empties the build directory.
    pub(super) starts_empty: bool,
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
    /// A workspace member, path dependency or vendored package.
    pub local: bool,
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

impl MetadataPackage {
    /// A path dependency has no source and stays local even inside Cargo's cache. Cargo reports
    /// a registry source for vendored packages. Only the path tells them apart.
    fn is_local(&self, external_roots: &[PathBuf]) -> bool {
        self.source.is_none() || !is_under(&self.manifest_path, external_roots)
    }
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
    /// choices and would otherwise reuse crates built under the previous plan. All builds of a plan
    /// that start empty share a second one.
    // @mara implements REQ-INSTRUMENTATION
    pub fn prepare(mut options: BuildOptions) -> io::Result<Self> {
        options.directory = options.directory.canonicalize()?;
        options.ripple = options.ripple.canonicalize()?;

        // All features and platforms, so the graph covers whatever the build enables.
        let mut command = options.cargo(["metadata", "--format-version=1", "--all-features"]);
        options.add_project_args(&mut command);
        let metadata: Metadata = serde_json::from_slice(&run("cargo metadata", command)?.stdout)?;

        let external_roots = external_roots(&options)?;
        let settings = cargo_config(&options, &["--show-origin"])?;
        let plan = Plan {
            version: PLAN_VERSION,
            instrumented_externals: instrumented_externals(&metadata, &external_roots),
            workspace_root: metadata.workspace_root,
            external_roots,
            user_wrapper: user_wrapper(&options, &settings)?,
            user_compiler: names_compiler(&options, &settings),
        };
        let content = serde_json::to_vec_pretty(&plan)?;
        let mut hasher = DefaultHasher::new();
        content.hash(&mut hasher);
        // @mara implements ADR-CONTEXT-INPUTS
        let mut values = options.environment.values();
        let starts_empty = values.any(|value| value.to_str().is_none());
        let suffix = if starts_empty { "-not-utf8" } else { "" };
        let root = metadata
            .target_directory
            .join("ripple")
            .join(format!("build-{:016x}{suffix}", hasher.finish()));
        create_target(&metadata.target_directory)?;
        install(&root, &content, &options.ripple)?;

        Ok(Self {
            packages: metadata
                .packages
                .into_iter()
                .map(|package| {
                    let local = package.is_local(&plan.external_roots);
                    let dir = package_dir(&package.manifest_path).to_owned();
                    let name = PackageName(package.name);
                    (package.id, Package { name, dir, local })
                })
                .collect(),
            output_dirs: [Some(metadata.target_directory), metadata.build_directory]
                .into_iter()
                .flatten()
                .collect(),
            options,
            root,
            starts_empty,
            plan,
        })
    }

    /// Start a Cargo command, such as `["test", "--no-run"]` or `["nextest", "run"]`, that uses
    /// this build. The command already contains the project options and the target directory.
    ///
    /// Test processes inherit the user's environment except for [`Self::replaced_variables`].
    pub fn command<S: AsRef<OsStr>>(&self, subcommand: impl IntoIterator<Item = S>) -> Command {
        let mut command = self.options.cargo(subcommand);
        self.options.add_project_args(&mut command);
        // Prefer arguments. Tests that run Cargo would inherit variables, and `RUSTC_WRAPPER`
        // would override the configuration of the workspace they build.
        command
            .arg("--target-dir")
            .arg(self.root.join("target"))
            .arg("--config")
            .arg(path_setting("build.build-dir", &self.root.join("build")))
            .arg("--config")
            .arg(path_setting("build.rustc-wrapper", &self.wrapper()))
            // Build scripts and procedural macros must not write profiles into the source tree.
            .env("LLVM_PROFILE_FILE", "/dev/null");
        if let Some(wrapper) = self.options.variable("RUSTC_WRAPPER") {
            // The variable would override our build.rustc-wrapper. Pass its original value
            // to tests through Cargo's [env] so each nested build resolves it from its own directory.
            command
                .env_remove("RUSTC_WRAPPER")
                .arg("--config")
                .arg(path_setting("env.RUSTC_WRAPPER", Path::new(wrapper)));
        }
        command
    }

    /// Discover and run tests from this build. Pass the options as for [`Nextest`].
    // @mara implements REQ-INSTRUMENTATION
    pub fn nextest(&self, common_args: &[OsString], filter_args: &[OsString]) -> Nextest {
        let command = self.command::<&str>([]);
        // `Nextest` starts from the environment of this process. Drop what the user's lacks.
        let inherited = std::env::vars_os().map(|(name, _)| (name, None));
        let requested = command
            .get_envs()
            .map(|(name, value)| (name.to_owned(), value.map(OsStr::to_owned)));
        Nextest {
            working_directory: self.options.directory.clone(),
            environment: inherited.chain(requested).collect(),
            common_args: command
                .get_args()
                .map(OsStr::to_owned)
                .chain(common_args.iter().cloned())
                .collect(),
            filter_args: filter_args.to_vec(),
        }
    }

    pub(crate) fn workspace_root(&self) -> &Path {
        &self.plan.workspace_root
    }

    /// Holds private files of one collection. Ordinary builds and other plans do not read it.
    pub(crate) fn scratch_parent(&self) -> &Path {
        self.root.parent().unwrap_or(&self.root)
    }

    /// The `cargo-ripple` executable.
    pub(crate) fn ripple(&self) -> &Path {
        &self.options.ripple
    }

    /// The variables that [`Self::command`] changes, with the user's values. `None` means unset.
    ///
    /// A target runner that applies these gives the test its ordinary environment. The runner is
    /// a separate process, so the values must be passed to it. To collect coverage, it sets its
    /// own `LLVM_PROFILE_FILE` afterwards.
    pub fn replaced_variables(&self) -> BTreeMap<OsString, Option<OsString>> {
        let profile = self
            .options
            .variable("LLVM_PROFILE_FILE")
            .map(OsStr::to_owned);
        let mut original = BTreeMap::from([("LLVM_PROFILE_FILE".into(), profile)]);
        if let Some(wrapper) = self.options.variable("RUSTC_WRAPPER") {
            original.insert("RUSTC_WRAPPER".into(), Some(wrapper.to_owned()));
        }
        original
    }

    fn wrapper(&self) -> PathBuf {
        self.root.join(LINK_NAME)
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
            command.arg(joined("--manifest-path", Some(manifest)));
        }
    }

    fn variable(&self, name: &str) -> Option<&OsStr> {
        self.environment.get(OsStr::new(name)).map(|value| &**value)
    }
}

/// Packages under Cargo's home that are local or depend on local code, even indirectly.
fn instrumented_externals(metadata: &Metadata, external_roots: &[PathBuf]) -> BTreeSet<PathBuf> {
    let mut dependents: HashMap<&str, Vec<&str>> = HashMap::new();
    for node in &metadata.resolve.nodes {
        for dependency in &node.dependencies {
            dependents.entry(dependency).or_default().push(&node.id);
        }
    }
    let mut pending: Vec<&str> = metadata
        .packages
        .iter()
        .filter(|package| package.is_local(external_roots))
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
        .filter(|package| {
            is_under(&package.manifest_path, external_roots) && reached.contains(&*package.id)
        })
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

/// Only Cargo can apply its includes, merging and `--config` rules. `cargo config` is unstable, so
/// enable it for this process alone. If it disappears, fail here rather than build without the
/// user's wrapper.
fn cargo_config(options: &BuildOptions, args: &[&str]) -> io::Result<String> {
    let mut command = options.cargo(["-Zunstable-options", "config", "get"]);
    command.args(args).env("RUSTC_BOOTSTRAP", "1");
    // `cargo config` ignores this variable. It ranks just below the user's `--config`.
    if let Some(value) = options.variable("CARGO_BUILD_RUSTC_WRAPPER") {
        command
            .arg("--config")
            .arg(path_setting("build.rustc-wrapper", Path::new(value)));
    }
    command.args(&options.global_args);
    String::from_utf8(run("cargo config get", command)?.stdout).map_err(io::Error::other)
}

/// Whether a variable or the configuration names the compiler, rather than Cargo finding it.
fn names_compiler(options: &BuildOptions, settings: &str) -> bool {
    let mut variables = ["RUSTC", "CARGO_BUILD_RUSTC"].iter();
    variables.any(|name| options.variable(name).is_some())
        || settings
            .lines()
            .any(|line| line.starts_with("build.rustc = "))
}

/// Find the wrapper Cargo would use without Ripple. `settings` lists Cargo's configuration with
/// the origin of each value.
fn user_wrapper(options: &BuildOptions, settings: &str) -> io::Result<Option<PathBuf>> {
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

    let Some(line) = settings
        .lines()
        .find(|line| line.starts_with("build.rustc-wrapper = "))
    else {
        return Ok(None);
    };
    let value: String = serde_json::from_str(&cargo_config(
        options,
        &["build.rustc-wrapper", "--format=json-value"],
    )?)?;
    let base = origin_base(line, &options.directory);
    let base = base.as_deref().unwrap_or(&options.directory);
    Ok(resolve(OsStr::new(&value), base))
}

/// A value for `--config`. JSON escapes are also valid in a TOML basic string.
fn path_setting(name: &str, path: &Path) -> String {
    format!("{name}={}", serde_json::Value::from(path.to_string_lossy()))
}

/// Cargo marks a target directory as a cache only if it creates the directory itself. The mark tells
/// backup tools, and a later request that uses another target directory, to leave this one out.
fn create_target(directory: &Path) -> io::Result<()> {
    if directory.exists() {
        return Ok(());
    }
    std::fs::create_dir_all(directory)?;
    std::fs::write(
        directory.join("CACHEDIR.TAG"),
        "Signature: 8a477f597d28d172789f06886806bc55\n\
         # This file is a cache directory tag created by cargo-ripple.\n\
         # For information about cache directory tags see https://bford.info/cachedir/\n",
    )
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
