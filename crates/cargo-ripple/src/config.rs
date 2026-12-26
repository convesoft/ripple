//! Reads Ripple's configuration from the Cargo manifest and applies its path rules.
//!
//! The `ripple` table belongs in `[workspace.metadata]`, or in `[package.metadata]` for a single
//! crate. Every problem in it is an error, since a rule dropped in silence would lose tests.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::process::ExitStatus;

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::PackageName;
use crate::items::SourcePath;
use crate::items::workspace::PathBase;
use crate::nextest::{DiscoveryError, Nextest, TestId, TestSuite, joined, message};
use crate::process;

mod packages;
mod pattern;

pub use packages::{LocalPackage, LocalPackages};
use pattern::Pattern;

/// The configuration format that this build reads.
// @mara implements REQ-FORMAT-VERSIONS
pub const CONFIGURATION_VERSION: u64 = 1;

/// What Cargo reports about the workspace, found without resolving its dependencies.
#[derive(Clone, Debug)]
pub struct Workspace {
    pub root: PathBuf,
    /// The packages, as `name@version`, that Cargo builds in the requested directory if no option
    /// names any.
    pub default_members: BTreeSet<String>,
    /// By manifest.
    members: BTreeMap<PathBuf, Member>,
    /// The directories that hold the build outputs of the request, for [`WorkspaceSnapshot`].
    ///
    /// [`WorkspaceSnapshot`]: crate::items::workspace::WorkspaceSnapshot
    pub output_directories: Vec<PathBuf>,
    pub configuration: Configuration,
}

/// A local package as Cargo describes it.
#[derive(Clone, Debug)]
struct Member {
    name: PackageName,
    /// The directories of its path dependencies of every kind.
    dependencies: BTreeSet<PathBuf>,
    /// Those that are normal dependencies.
    normal: BTreeSet<PathBuf>,
    /// Those that are build dependencies. Empty without a build script, which alone can call them.
    build: BTreeSet<PathBuf>,
    proc_macro: bool,
    /// The source files of its build scripts and procedural macros.
    compile_time: BTreeSet<PathBuf>,
}

/// The manifests and packages that define local code. Every path is canonical.
pub(crate) struct LocalCode {
    pub manifests: BTreeSet<PathBuf>,
    /// By directory.
    pub packages: BTreeMap<PathBuf, LocalPackage>,
}

/// The `ripple` table. Without one, there are no rules and no declared inputs.
#[derive(Clone, Debug, Default)]
pub struct Configuration {
    /// In the order of the manifest.
    pub rules: Vec<PathRule>,
    /// The names of environment variables that tests depend on.
    pub environment: BTreeSet<String>,
    /// Programs and files that tests depend on. A name without a slash is a program on `PATH`.
    /// Any other name is a path from the reported root, or an absolute path.
    pub runtime: BTreeSet<String>,
    /// Files that the workspace builds and that tests find beside their programs. Each is a path
    /// below the target directory, given like one in `runtime`.
    pub built: BTreeSet<String>,
}

/// Tests to add when a matching path changes.
#[derive(Clone, Debug)]
pub struct PathRule {
    /// The TOML path of the rule, such as `workspace.metadata.ripple.rule[0]`.
    pub field: String,
    pub filterset: String,
    paths: Vec<Pattern>,
}

/// A rule that applies to a set of changes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RuleMatch {
    /// An index into [`Configuration::rules`].
    pub rule: usize,
    /// The changed paths that the rule names.
    pub paths: BTreeSet<SourcePath>,
    /// Those of the given tests that satisfy the filterset. It can be empty.
    pub tests: BTreeSet<TestId>,
}

impl Workspace {
    /// Read the workspace that `nextest` tests.
    // @mara implements ADR-CARGO-METADATA
    pub fn read(nextest: &Nextest) -> Result<Self, ConfigError> {
        let manifest = nextest.manifest_path().map_err(ConfigError::Request)?;
        let metadata = Metadata::read(nextest, manifest.as_deref())?;
        let default_members = metadata
            .packages
            .iter()
            .filter(|package| metadata.workspace_default_members.contains(&package.id));
        Ok(Self {
            output_directories: metadata.output_directories(nextest)?,
            default_members: default_members
                .map(|package| format!("{}@{}", package.name, package.version))
                .collect(),
            configuration: Configuration::find(&metadata, nextest)?,
            members: metadata.members(),
            root: metadata.workspace_root,
        })
    }

    /// Everything that defines local code: the workspace, its members, and the path dependencies
    /// outside it with the workspaces they inherit from. `replacements` names the directories of
    /// local packages that Cargo uses in place of others.
    ///
    /// Cargo removes `..` from a path without looking at symbolic links. So keep the paths as Cargo
    /// writes them until the search is complete.
    pub(crate) fn local_code(
        &self,
        nextest: &Nextest,
        replacements: impl IntoIterator<Item = PathBuf>,
    ) -> Result<LocalCode, ConfigError> {
        let mut manifests = BTreeSet::from([self.root.join("Cargo.toml")]);
        let mut known = self.members.clone();
        let replacements = replacements.into_iter();
        let replacements: BTreeSet<_> = replacements.map(|path| without_dots(&path)).collect();
        let mut pending: Vec<_> = replacements
            .iter()
            .map(|path| path.join("Cargo.toml"))
            .collect();
        pending.extend(self.members.keys().cloned());
        let mut visited = BTreeSet::new();
        while let Some(manifest) = pending.pop() {
            if !visited.insert(manifest.clone()) {
                continue;
            }
            if !known.contains_key(&manifest) {
                let metadata = Metadata::read(nextest, Some(manifest.as_os_str()))?;
                manifests.insert(metadata.workspace_root.join("Cargo.toml"));
                known.extend(metadata.members());
            }
            let Some(member) = known.get(&manifest) else {
                return Err(ConfigError::Path {
                    path: manifest,
                    source: io::Error::other("Cargo reports no package there"),
                });
            };
            let dependencies = member.dependencies.iter();
            pending.extend(dependencies.map(|path| path.join("Cargo.toml")));
        }

        let replaced = all_canonical(&replacements)?;
        let mut packages = BTreeMap::new();
        for manifest in &visited {
            let (Some(member), Some(directory)) = (known.get(manifest), manifest.parent()) else {
                continue;
            };
            let directory = canonical(directory)?;
            // A replacement can stand for a path dependency, or for a remote one that only other
            // remote packages name. Nothing here lists those.
            let dependencies = member.dependencies.iter().chain(&replacements);
            let package = LocalPackage {
                name: member.name.clone(),
                dependencies: all_canonical(dependencies)?,
                normal: all_canonical(&member.normal)?,
                build: all_canonical(&member.build)?,
                replaces: replaced.contains(&directory),
                proc_macro: member.proc_macro,
                compile_time: member.compile_time.clone(),
            };
            packages.insert(directory, package);
        }
        manifests.append(&mut visited);
        let manifests = manifests.iter().map(|path| canonical(path));
        Ok(LocalCode {
            manifests: manifests.collect::<Result<_, _>>()?,
            packages,
        })
    }
}

impl Metadata {
    fn read(nextest: &Nextest, manifest: Option<&OsStr>) -> Result<Self, ConfigError> {
        let mut command = nextest.cargo();
        command.args(["metadata", "--no-deps", "--format-version=1"]);
        if let Some(manifest) = manifest {
            command.arg(joined("--manifest-path", Some(manifest)));
        }
        // A manifest can need these to load, for example to find a registry it names.
        for setting in nextest.option_values("--config") {
            command.arg(joined("--config", Some(setting)));
        }
        let output = process::output(&mut command).map_err(ConfigError::Start)?;
        if !output.status.success() {
            return Err(ConfigError::Failed {
                status: output.status,
                message: message(&command, &output),
            });
        }
        serde_json::from_slice(&output.stdout).map_err(ConfigError::Unreadable)
    }

    /// The target directory that Cargo reports, and the one that `--target-dir` names. Cargo does
    /// not report the second, and an instrumented build still uses the first.
    ///
    /// Each path starts at the canonical workspace root if it lies below the root. No other link is
    /// followed, since one could lead to sources. A directory that holds a package of the workspace
    /// holds sources, so the result does not name it. The manifest can be a link, so its real path
    /// does not tell where the package lies.
    // @mara implements REQ-WORKSPACE-CHANGES
    fn output_directories(&self, nextest: &Nextest) -> Result<Vec<PathBuf>, ConfigError> {
        let root = canonical(&self.workspace_root)?;
        let mut packages = Vec::new();
        for manifest in self.packages.iter().map(|package| &package.manifest_path) {
            packages.push(canonical(manifest)?);
            packages.push(canonical(manifest.parent().unwrap_or(manifest))?);
        }
        let directories = self.target_directories(nextest);
        let directories = directories.filter_map(|directory| {
            let directory = match directory.strip_prefix(&self.workspace_root) {
                Ok(below) => root.join(below),
                Err(_) => directory,
            };
            without_parents(&directory)
        });
        Ok(directories
            .filter(|directory| !root.starts_with(directory))
            .filter(|directory| !packages.iter().any(|path| path.starts_with(directory)))
            .collect())
    }

    /// The configured target directory, and the one that `--target-dir` names.
    fn target_directories(&self, nextest: &Nextest) -> impl Iterator<Item = PathBuf> {
        let requested = nextest.option_values("--target-dir").pop();
        let requested = requested.map(|path| nextest.working_directory.join(path));
        [Some(self.target_directory.clone()), requested]
            .into_iter()
            .flatten()
    }

    fn members(&self) -> BTreeMap<PathBuf, Member> {
        let packages = self.packages.iter().map(|package| {
            // Cargo names every dependency here, also an optional one or one of another target.
            let paths = |included: fn(&Dependency) -> bool| {
                let dependencies = package.dependencies.iter();
                let dependencies = dependencies.filter(move |found| included(found));
                dependencies.filter_map(|found| found.path.clone())
            };
            let is = |target: &Target, kind: &str| target.kind.iter().any(|found| found == kind);
            let compile_time = package
                .targets
                .iter()
                .filter(|target| is(target, "custom-build") || is(target, "proc-macro"));
            let has_script = package
                .targets
                .iter()
                .any(|target| is(target, "custom-build"));
            let build = paths(|found| found.kind.as_deref() == Some("build"));
            let member = Member {
                name: PackageName(package.name.clone()),
                dependencies: paths(|_| true).collect(),
                normal: paths(|found| found.kind.is_none()).collect(),
                build: build.filter(|_| has_script).collect(),
                proc_macro: package
                    .targets
                    .iter()
                    .any(|target| is(target, "proc-macro")),
                compile_time: compile_time.map(|target| target.src_path.clone()).collect(),
            };
            (package.manifest_path.clone(), member)
        });
        packages.collect()
    }
}

impl Configuration {
    /// Read the workspace that `nextest` tests.
    pub fn read(nextest: &Nextest) -> Result<Self, ConfigError> {
        Workspace::read(nextest).map(|workspace| workspace.configuration)
    }

    fn find(metadata: &Metadata, nextest: &Nextest) -> Result<Self, ConfigError> {
        let workspace = metadata.workspace_root.join("Cargo.toml");
        let shared = metadata.metadata.get("ripple");
        let mut table = shared.map(|value| (workspace, "workspace.metadata.ripple", value));
        for package in &metadata.packages {
            let Some(value) = package.metadata.get("ripple") else {
                continue;
            };
            let name = "package.metadata.ripple";
            if shared.is_some() || metadata.packages.len() > 1 {
                return Err(ConfigError::Invalid {
                    manifest: package.manifest_path.clone(),
                    field: name.into(),
                    problem: "is only for a single crate without `[workspace.metadata.ripple]`. \
                              Move its content to that table in the workspace manifest"
                        .into(),
                });
            }
            table = Some((package.manifest_path.clone(), name, value));
        }
        let Some((manifest, name, value)) = table else {
            return Ok(Self::default());
        };
        let configuration = Self::parse(&manifest, name, value)?;
        if !configuration.built.is_empty() {
            let table = Table::new(&manifest, name.into(), value)?;
            configuration.check_built(&table, metadata, nextest)?;
        }
        Ok(configuration)
    }

    /// Refuse a built file that no collection could link, or that `runtime` declares too. The
    /// answer does not depend on whether the file exists.
    // @mara implements ADR-BUILT-FILES
    fn check_built(
        &self,
        table: &Table<'_>,
        metadata: &Metadata,
        nextest: &Nextest,
    ) -> Result<(), ConfigError> {
        let base = PathBase::of(&metadata.workspace_root).map_err(|error| ConfigError::Path {
            path: metadata.workspace_root.clone(),
            source: io::Error::other(error),
        })?;
        let targets: Vec<_> = metadata
            .target_directories(nextest)
            .map(|directory| real(&directory))
            .collect();
        let place = |path: &Path| match (path.parent(), path.file_name()) {
            (Some(directory), Some(name)) => real(directory).join(name),
            _ => path.into(),
        };
        let compared: BTreeSet<_> = self
            .runtime_paths(&base.root)
            .map(|(_, path)| place(&path))
            .collect();
        for (name, path) in self.built_paths(&base.root) {
            // Start at the outermost directory. A `..` below it could lead back to a target
            // directory, but only while the directory before the `..` exists.
            let above = path.ancestors().skip(1);
            let start = above.filter(|above| targets.contains(&real(above))).last();
            let below = start.and_then(|start| path.strip_prefix(start).ok());
            let goes_up =
                |below: &Path| below.components().any(|part| part == Component::ParentDir);
            if below.is_none_or(goes_up) {
                let targets: Vec<_> = targets
                    .iter()
                    .map(|target| target.display().to_string())
                    .collect();
                return Err(table.invalid(
                    "built",
                    format!(
                        "names `{name}`, which does not lead down from the target directory {}, \
                         so Ripple cannot link it. Correct the path, or declare a file that lies \
                         elsewhere under `runtime`",
                        targets.join(" or ")
                    ),
                ));
            }
            if compared.contains(&place(&path)) {
                return Err(table.invalid(
                    "built",
                    format!(
                        "names `{name}`, which `runtime` names too. Keep it only in `built` if \
                         the workspace builds it, and otherwise only in `runtime`"
                    ),
                ));
            }
        }
        Ok(())
    }

    fn parse(manifest: &Path, name: &str, value: &Value) -> Result<Self, ConfigError> {
        let table = Table::new(manifest, name.into(), value)?;
        // Another version can have other fields, so check it first.
        let version = table.required("version", "Add `version = 1`")?;
        if version.as_u64() != Some(CONFIGURATION_VERSION) {
            return Err(table.invalid(
                "version",
                format!(
                    "is {version}, but this build of Ripple reads version \
                     {CONFIGURATION_VERSION}. Use a matching build or write `version = 1`"
                ),
            ));
        }
        table.reject_unknown(&["version", "rule", "environment", "runtime", "built"])?;

        let mut rules = Vec::new();
        if let Some(value) = table.fields.get("rule") {
            let Some(values) = value.as_array() else {
                let problem = format!("must be an array of tables. Write `[[{name}.rule]]`");
                return Err(table.invalid("rule", problem));
            };
            for (index, value) in values.iter().enumerate() {
                let field = format!("{name}.rule[{index}]");
                rules.push(PathRule::parse(Table::new(manifest, field, value)?)?);
            }
        }
        Ok(Self {
            rules,
            environment: table.names("environment", |name| !name.contains(['=', '\0']))?,
            runtime: table.names("runtime", |name| !name.contains('\0'))?,
            built: table.names("built", |name| !name.contains('\0'))?,
        })
    }

    /// The files declared under `runtime`, by name and by path.
    pub(crate) fn runtime_paths(&self, root: &Path) -> impl Iterator<Item = (&String, PathBuf)> {
        let names = self.runtime.iter().filter(|name| name.contains('/'));
        names.map(move |name| (name, root.join(name)))
    }

    fn built_paths(&self, root: &Path) -> impl Iterator<Item = (&String, PathBuf)> {
        self.built.iter().map(move |name| (name, root.join(name)))
    }

    /// Every file that a collection links: the key that declares it, its name, and its path.
    pub(crate) fn linked_paths(
        &self,
        root: &Path,
    ) -> impl Iterator<Item = (&'static str, &String, PathBuf)> {
        let runtime = self.runtime_paths(root);
        let runtime = runtime.map(|(name, path)| ("runtime", name, path));
        let built = self.built_paths(root);
        runtime.chain(built.map(|(name, path)| ("built", name, path)))
    }

    /// The changed paths that at least one rule names. This needs no build.
    // @mara implements ADR-CHANGE-EFFECTS
    pub fn explained<'a>(
        &self,
        changed: impl IntoIterator<Item = &'a SourcePath>,
    ) -> BTreeSet<SourcePath> {
        let named = |path: &&SourcePath| self.rules.iter().any(|rule| rule.names(path));
        changed.into_iter().filter(named).cloned().collect()
    }

    /// The changed paths that only rules with the filterset `none()` name, each with the fields of
    /// these rules. This needs no build.
    // @mara implements REQ-INPUT-RULES
    // @mara implements ADR-CHANGE-EFFECTS
    pub fn silencing<'a>(
        &self,
        changed: impl IntoIterator<Item = &'a SourcePath>,
    ) -> BTreeMap<SourcePath, Vec<String>> {
        let silencing = |path: &'a SourcePath| {
            let rules: Vec<_> = self.rules.iter().filter(|rule| rule.names(path)).collect();
            let silent = !rules.is_empty() && rules.iter().all(|rule| rule.selects_nothing());
            let fields = rules.iter().map(|rule| rule.field.clone());
            silent.then(|| (path.clone(), fields.collect()))
        };
        changed.into_iter().filter_map(silencing).collect()
    }

    /// The rules that name at least one of the changed paths, with those of `tests` that they add.
    /// `suite` must have listed the tests, and can exclude some of them from the request. Take the
    /// paths from [`WorkspaceSnapshot::changes_to`], which reports both sides of a rename.
    ///
    /// Nextest lists the tests once for each of these rules. It does not see the others, so an
    /// invalid filterset goes unnoticed until its rule applies.
    ///
    /// [`WorkspaceSnapshot::changes_to`]: crate::items::workspace::WorkspaceSnapshot::changes_to
    // @mara implements REQ-INPUT-RULES
    // @mara implements REQ-PATH-BASE
    pub fn matches<'a>(
        &self,
        suite: &TestSuite,
        tests: &BTreeSet<TestId>,
        changed: impl IntoIterator<Item = &'a SourcePath>,
    ) -> Result<Vec<RuleMatch>, RuleError> {
        let mut paths = vec![BTreeSet::new(); self.rules.len()];
        for path in changed {
            for (rule, paths) in self.rules.iter().zip(&mut paths) {
                if rule.names(path) {
                    paths.insert(path.clone());
                }
            }
        }
        let mut matches = Vec::new();
        for (index, (rule, paths)) in self.rules.iter().zip(paths).enumerate() {
            if paths.is_empty() {
                continue;
            }
            let tests = suite
                .matching(&rule.filterset, tests)
                .map_err(|source| RuleError {
                    field: format!("{}.filterset", rule.field),
                    filterset: rule.filterset.clone(),
                    source,
                })?;
            matches.push(RuleMatch {
                rule: index,
                paths,
                tests,
            });
        }
        Ok(matches)
    }
}

impl PathRule {
    fn names(&self, path: &SourcePath) -> bool {
        self.paths.iter().any(|pattern| pattern.is_match(path))
    }

    /// Only the text counts. A filterset that happens to match no test can be a mistake.
    fn selects_nothing(&self) -> bool {
        let written = self.filterset.chars().filter(|char| !char.is_whitespace());
        written.eq("none()".chars())
    }

    fn parse(table: Table<'_>) -> Result<Self, ConfigError> {
        table.reject_unknown(&["paths", "filterset"])?;

        let example = "Write a list of path patterns, such as `paths = [\"packages/**\"]`";
        let patterns = table.required("paths", example)?;
        let patterns = patterns
            .as_array()
            .filter(|patterns| !patterns.is_empty())
            .ok_or_else(|| table.invalid("paths", format!("names no paths. {example}")))?;
        let mut paths = Vec::new();
        for (index, pattern) in patterns.iter().enumerate() {
            let pattern = Pattern::parse(pattern)
                .map_err(|problem| table.invalid(&format!("paths[{index}]"), problem))?;
            paths.push(pattern);
        }

        let example = "Write a nextest filterset, such as `filterset = \"binary(host)\"`";
        let filterset = table.required("filterset", example)?;
        let filterset = filterset
            .as_str()
            .ok_or_else(|| table.invalid("filterset", format!("is not a string. {example}")))?;
        Ok(Self {
            filterset: filterset.into(),
            paths,
            field: table.name,
        })
    }
}

/// A table in a manifest, with the name to use in an error.
struct Table<'a> {
    manifest: &'a Path,
    name: String,
    fields: &'a Map<String, Value>,
}

impl<'a> Table<'a> {
    fn new(manifest: &'a Path, name: String, value: &'a Value) -> Result<Self, ConfigError> {
        match value {
            Value::Object(fields) => Ok(Self {
                manifest,
                name,
                fields,
            }),
            _ => Err(ConfigError::Invalid {
                manifest: manifest.into(),
                field: name,
                problem: format!("is {value}. Write a table"),
            }),
        }
    }

    fn required(&self, field: &str, correction: &str) -> Result<&'a Value, ConfigError> {
        let value = self.fields.get(field);
        value.ok_or_else(|| self.invalid(field, format!("is missing. {correction}")))
    }

    /// An optional list of names.
    // @mara implements ADR-DECLARED-INPUTS
    fn names(
        &self,
        field: &str,
        valid: impl Fn(&str) -> bool,
    ) -> Result<BTreeSet<String>, ConfigError> {
        let Some(value) = self.fields.get(field) else {
            return Ok(BTreeSet::new());
        };
        let example = "Write a list of names, such as `[\"TMPDIR\"]`";
        let names = value
            .as_array()
            .ok_or_else(|| self.invalid(field, format!("is {value}. {example}")))?;
        let name = |(index, value): (usize, &Value)| match value.as_str() {
            Some(name) if !name.is_empty() && valid(name) => Ok(name.to_owned()),
            _ => Err(self.invalid(
                &format!("{field}[{index}]"),
                format!("is {value}, which is not a valid name. {example}"),
            )),
        };
        names.iter().enumerate().map(name).collect()
    }

    fn reject_unknown(&self, known: &[&str]) -> Result<(), ConfigError> {
        match self
            .fields
            .keys()
            .find(|field| !known.contains(&field.as_str()))
        {
            Some(field) => Err(self.invalid(
                field,
                format!(
                    "is not a known field. Remove it or use one of `{}`",
                    known.join("`, `")
                ),
            )),
            None => Ok(()),
        }
    }

    fn invalid(&self, field: &str, problem: String) -> ConfigError {
        ConfigError::Invalid {
            manifest: self.manifest.into(),
            field: format!("{}.{field}", self.name),
            problem,
        }
    }
}

#[derive(Debug)]
pub enum ConfigError {
    /// The options for nextest name no single request.
    Request(io::Error),
    Start(io::Error),
    /// Cargo rejected the workspace.
    Failed {
        status: ExitStatus,
        /// What Cargo said, unless it can repeat a `--config` value.
        message: String,
    },
    Unreadable(serde_json::Error),
    /// A manifest that Cargo names cannot be found.
    Path {
        path: PathBuf,
        source: io::Error,
    },
    Invalid {
        manifest: PathBuf,
        /// The TOML path of the field. Arrays count from 0.
        field: String,
        /// What is wrong and how to correct it. It reads on from the field.
        problem: String,
    },
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Request(error) => error.fmt(f),
            Self::Start(error) => write!(f, "could not start cargo metadata: {error}"),
            Self::Failed { status, message } => {
                write!(f, "cargo metadata failed ({status}): {message}")
            }
            Self::Unreadable(error) => {
                write!(f, "could not read the output of cargo metadata: {error}")
            }
            Self::Path { path, source } => write!(f, "cannot find {}: {source}", path.display()),
            Self::Invalid {
                manifest,
                field,
                problem,
            } => write!(f, "{}: `{field}` {problem}", manifest.display()),
        }
    }
}

impl std::error::Error for ConfigError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Request(error) | Self::Start(error) | Self::Path { source: error, .. } => {
                Some(error)
            }
            Self::Unreadable(error) => Some(error),
            Self::Failed { .. } | Self::Invalid { .. } => None,
        }
    }
}

/// Nextest could not list the tests of a rule. It never means that the rule has none.
#[derive(Debug)]
pub struct RuleError {
    /// The TOML path of the filterset.
    pub field: String,
    pub filterset: String,
    pub source: DiscoveryError,
}

impl fmt::Display for RuleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "could not list the tests of `{}`, which is `{}`: {}",
            self.field, self.filterset, self.source
        )
    }
}

impl std::error::Error for RuleError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}

/// Cargo reports a missing `metadata` table as null, which has no fields either.
#[derive(Deserialize)]
struct Metadata {
    workspace_root: PathBuf,
    /// As configured, so it can hold `..`.
    target_directory: PathBuf,
    /// Package IDs.
    workspace_default_members: Vec<String>,
    metadata: Value,
    /// Only workspace members, because of `--no-deps`.
    packages: Vec<Package>,
}

#[derive(Deserialize)]
struct Package {
    id: String,
    name: String,
    version: String,
    manifest_path: PathBuf,
    metadata: Value,
    dependencies: Vec<Dependency>,
    targets: Vec<Target>,
}

#[derive(Deserialize)]
struct Target {
    kind: Vec<String>,
    src_path: PathBuf,
}

#[derive(Deserialize)]
struct Dependency {
    /// The directory of a path dependency.
    path: Option<PathBuf>,
    /// `dev` or `build`. `None` for a normal dependency.
    kind: Option<String>,
}

fn all_canonical<'a>(
    paths: impl IntoIterator<Item = &'a PathBuf>,
) -> Result<BTreeSet<PathBuf>, ConfigError> {
    paths.into_iter().map(|path| canonical(path)).collect()
}

fn canonical(path: &Path) -> Result<PathBuf, ConfigError> {
    std::fs::canonicalize(path).map_err(|source| ConfigError::Path {
        path: path.into(),
        source,
    })
}

/// Resolve `.` and `..`. `None` if `..` follows a link, since the system then goes to the parent of
/// what the link names.
fn without_parents(path: &Path) -> Option<PathBuf> {
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir if result.is_symlink() => return None,
            Component::ParentDir => {
                result.pop();
            }
            other => result.push(other),
        }
    }
    Some(result)
}

/// Resolve `.` and `..` as Cargo does, without looking at symbolic links.
pub(crate) fn without_dots(path: &Path) -> PathBuf {
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                result.pop();
            }
            other => result.push(other),
        }
    }
    result
}

/// The canonical path, also of a file or directory that does not exist.
pub(crate) fn real(path: &Path) -> PathBuf {
    path.canonicalize()
        .unwrap_or_else(|_| match (path.parent(), path.file_name()) {
            (Some(directory), Some(name)) => real(directory).join(name),
            _ => path.into(),
        })
}

/// Every symbolic link on the way from an absolute path to what it names, each by its real place,
/// and the real place of what it names. Nothing need exist there.
// @mara implements ADR-CHANGE-EFFECTS
// @mara implements ADR-COLLECTION-INPUTS
pub(crate) fn follow(path: &Path) -> (BTreeSet<PathBuf>, PathBuf) {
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
            let target = fs::read_link(&place).ok();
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

/// Where `path` leads by its text from the canonical `directory`. `None` if it does not start there
/// or goes up again.
pub(crate) fn place_below(directory: &Path, path: &Path) -> Option<PathBuf> {
    let mut above = path.ancestors().skip(1);
    let above = above.find(|above| real(above) == directory)?;
    let below = path.strip_prefix(above).ok()?;
    let goes_up = below.components().any(|part| part == Component::ParentDir);
    (!goes_up).then(|| below.into())
}
