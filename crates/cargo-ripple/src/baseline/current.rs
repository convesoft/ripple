//! Finds the inputs of a requested suite without building it or listing its tests.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::{self, File};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Deserialize;

use super::{Context, InputName, Value};
use crate::build::wrapper::INSTRUMENTATION;
use crate::capabilities;
use crate::config::Workspace;
use crate::nextest::Nextest;

/// An input that cannot be found out. It never stands for an absent one.
#[derive(Debug)]
pub enum ContextError {
    Io {
        path: PathBuf,
        source: io::Error,
    },
    /// Cargo, rustc or nextest failed or gave an answer that Ripple cannot read.
    Tool {
        command: String,
        problem: String,
    },
    Manifest {
        path: PathBuf,
        problem: String,
    },
}

/// The parts of Cargo's configuration that change a build. A map keeps one order.
#[derive(Default, Deserialize)]
#[serde(default)]
struct CargoConfig {
    build: BuildSection,
    /// By triple or `cfg(...)`. Other keys of this table have other types.
    target: BTreeMap<String, serde_json::Value>,
    profile: Option<serde_json::Value>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct BuildSection {
    rustc: Option<String>,
    rustflags: Option<serde_json::Value>,
    target: Option<OneOrMore>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum OneOrMore {
    One(String),
    More(Vec<String>),
}

impl Context {
    /// The inputs that a collection of `nextest` would record now.
    ///
    /// Pass the user's own request, since an instrumented build adds options of its own. `root` is
    /// the reported root. A missing lockfile is an input too, and a build creates it.
    // @mara implements REQ-CONTEXT
    // @mara implements ADR-CONTEXT-INPUTS
    pub fn current(
        nextest: &Nextest,
        workspace: &Workspace,
        root: &Path,
    ) -> Result<Self, ContextError> {
        let config = cargo_config(nextest)?;
        let (toolchain, host) = compiler(nextest, &config)?;
        let mut version = nextest.cargo();
        version.args(["nextest", "--version"]);
        let version = first_line(&run("cargo nextest --version", version)?);
        let executable = Path::new("/proc/self/exe");
        let build = capabilities::build_identifier().map_err(io_error(executable))?;

        let mut inputs = BTreeMap::from([
            (InputName::CollectorBuild, build),
            (
                InputName::Instrumentation,
                Value::Text(INSTRUMENTATION.into()),
            ),
            (InputName::Toolchain, Value::Text(toolchain)),
            (InputName::Nextest, Value::Text(version)),
            (
                InputName::Target,
                Value::Text(target(nextest, &config, &host)?),
            ),
            (InputName::Manifests, manifests(workspace)?),
            (
                InputName::Lockfile,
                file(&workspace.root.join("Cargo.lock"))?,
            ),
            (InputName::Features, Value::Text(features(nextest))),
            (
                InputName::CompilerFlags,
                Value::Text(compiler_flags(nextest, &config)),
            ),
            (
                InputName::CargoProfile,
                Value::Text(cargo_profile(nextest, &config)),
            ),
            (
                InputName::NextestProfile,
                Value::Text(nextest_profile(nextest, workspace)?),
            ),
        ]);
        for name in &workspace.configuration.environment {
            let value = match nextest.variable(name) {
                Some(value) => Value::digest_of(value.as_encoded_bytes()),
                None => Value::Text("unset".into()),
            };
            inputs.insert(InputName::Environment(name.clone()), value);
        }
        for name in &workspace.configuration.runtime {
            let value = runtime(nextest, root, name)?;
            inputs.insert(InputName::Runtime(name.clone()), value);
        }
        Ok(Self(inputs))
    }
}

/// Only Cargo can merge its configuration files. `cargo config` is unstable, so enable it for this
/// process alone.
fn cargo_config(nextest: &Nextest) -> Result<CargoConfig, ContextError> {
    let mut command = nextest.cargo();
    command
        .args(["-Zunstable-options", "config", "get", "--format=json"])
        .env("RUSTC_BOOTSTRAP", "1");
    for setting in nextest.option_values("--config", None) {
        command.arg("--config").arg(setting);
    }
    let name = "cargo config get";
    let output = run(name, command)?;
    serde_json::from_str(&output).map_err(|error| ContextError::Tool {
        command: name.into(),
        problem: error.to_string(),
    })
}

/// The version of the compiler that Cargo calls, and its host.
fn compiler(nextest: &Nextest, config: &CargoConfig) -> Result<(String, String), ContextError> {
    let program = set(nextest, "RUSTC")
        .or_else(|| set(nextest, "CARGO_BUILD_RUSTC"))
        .or_else(|| config.build.rustc.as_ref().map(OsString::from))
        .unwrap_or_else(|| "rustc".into());
    let program = if program.as_encoded_bytes().contains(&b'/') {
        nextest.working_directory.join(program).into()
    } else {
        program
    };
    let mut command = nextest.program(&program);
    command.arg("-vV");
    let name = format!("{} -vV", program.display());
    let output = run(&name, command)?;
    let host = output.lines().find_map(|line| line.strip_prefix("host: "));
    let host = host.ok_or_else(|| ContextError::Tool {
        command: name,
        problem: "the output names no host".into(),
    })?;
    Ok((first_line(&output), host.to_owned()))
}

/// Naming the host as the target changes a build, because Cargo then stops passing the compiler
/// flags to build scripts.
fn target(nextest: &Nextest, config: &CargoConfig, host: &str) -> Result<String, ContextError> {
    let mut targets: Vec<OsString> = nextest.option_values("--target", None);
    if targets.is_empty() {
        targets.extend(set(nextest, "CARGO_BUILD_TARGET"));
    }
    if targets.is_empty() {
        targets = match &config.build.target {
            Some(OneOrMore::One(target)) => vec![target.into()],
            Some(OneOrMore::More(targets)) => targets.iter().map(Into::into).collect(),
            None => return Ok(format!("{host} (host)")),
        };
    }
    let mut names = Vec::new();
    for target in targets {
        let path = nextest.working_directory.join(&target);
        let mut name = target.to_string_lossy().into_owned();
        if let (Some(stem), Some("json")) =
            (path.file_stem(), path.extension().and_then(OsStr::to_str))
        {
            // A specification of the user's own.
            name = format!("{} {}", stem.display(), file(&path)?);
        }
        names.push(name);
    }
    names.sort();
    Ok(format!("{} on {host}", names.join(", ")))
}

/// One digest over the parsed manifests of the workspace and its members.
fn manifests(workspace: &Workspace) -> Result<Value, ContextError> {
    let root = ("", &workspace.root.join("Cargo.toml"));
    let members = workspace.members.iter().map(|(name, path)| (&**name, path));
    let mut manifests = BTreeMap::new();
    for (name, path) in [root].into_iter().chain(members) {
        let mut manifest = parse(path)?;
        // Cargo ignores these when it builds. Ripple's own configuration is in one of them.
        for table in ["package", "workspace"] {
            if let Some(toml::Value::Table(table)) = manifest.get_mut(table) {
                table.remove("metadata");
            }
        }
        manifests.insert(name, manifest);
    }
    digest_of_tables(&manifests, &workspace.root)
}

fn features(nextest: &Nextest) -> String {
    let requested = nextest.option_values("--features", Some('F'));
    let mut features = BTreeSet::new();
    for list in &requested {
        let list = list.to_string_lossy();
        let names = list.split([',', ' ']).filter(|name| !name.is_empty());
        features.extend(names.map(str::to_owned));
    }
    let base = if nextest.has_flag("--all-features", None) {
        return "all".into();
    } else if nextest.has_flag("--no-default-features", None) {
        "none"
    } else {
        "default"
    };
    [base.to_owned()]
        .into_iter()
        .chain(features)
        .collect::<Vec<_>>()
        .join(", ")
}

/// Each variable replaces every setting after it, as in Cargo. Which `target` tables apply takes a
/// compiler call to decide, so name them all.
fn compiler_flags(nextest: &Nextest, config: &CargoConfig) -> String {
    if let Some(flags) = nextest.variable("CARGO_ENCODED_RUSTFLAGS") {
        return or_none(flags.to_string_lossy().replace('\x1f', " "));
    }
    if let Some(flags) = nextest.variable("RUSTFLAGS") {
        let flags = flags.to_string_lossy();
        return or_none(flags.split_whitespace().collect::<Vec<_>>().join(" "));
    }
    let mut settings = Vec::new();
    if let Some(flags) = &config.build.rustflags {
        settings.push(format!("build.rustflags = {flags}"));
    }
    for (target, table) in &config.target {
        if let Some(flags) = table.get("rustflags") {
            settings.push(format!("target.{target}.rustflags = {flags}"));
        }
    }
    settings.extend(assignments(nextest, |name| {
        name == "CARGO_BUILD_RUSTFLAGS"
            || name.starts_with("CARGO_TARGET_") && name.ends_with("_RUSTFLAGS")
    }));
    or_none(settings.join("; "))
}

/// The manifests hold the settings of the profile. This adds what overrides them.
fn cargo_profile(nextest: &Nextest, config: &CargoConfig) -> String {
    let named = nextest.option_values("--cargo-profile", None).pop();
    let name = match named {
        Some(name) => name.to_string_lossy().into_owned(),
        None if nextest.has_flag("--release", Some('r')) => "release".into(),
        None => "dev".into(),
    };
    let mut parts = vec![name];
    parts.extend(
        config
            .profile
            .iter()
            .map(|profile| format!("profile = {profile}")),
    );
    parts.extend(assignments(nextest, |name| {
        name.starts_with("CARGO_PROFILE_")
    }));
    parts.join("; ")
}

/// The name of the profile and a digest of the files that define it, without what only changes how
/// many tests run at once or how often.
fn nextest_profile(nextest: &Nextest, workspace: &Workspace) -> Result<String, ContextError> {
    let name = nextest
        .option_values("--profile", Some('P'))
        .pop()
        .or_else(|| set(nextest, "NEXTEST_PROFILE"));
    let name = name.map_or("default".into(), |name| name.to_string_lossy().into_owned());

    let mut files = Vec::new();
    let standard = workspace.root.join(".config/nextest.toml");
    match nextest.option_values("--config-file", None).pop() {
        Some(path) => files.push((String::new(), nextest.working_directory.join(path))),
        None if standard.exists() => files.push((String::new(), standard)),
        None => {}
    }
    for value in nextest.option_values("--tool-config-file", None) {
        let value = value.to_string_lossy().into_owned();
        if let Some((tool, path)) = value.split_once(':') {
            files.push((tool.to_owned(), nextest.working_directory.join(path)));
        }
    }
    if files.is_empty() {
        return Ok(format!("{name}, no configuration file"));
    }
    let mut tables = Vec::new();
    for (tool, path) in files {
        let mut table = parse(&path)?;
        if let Some(toml::Value::Table(profiles)) = table.get_mut("profile") {
            for profile in profiles
                .iter_mut()
                .filter_map(|(_, value)| value.as_table_mut())
            {
                drop_scheduling(profile);
                let overrides = profile
                    .get_mut("overrides")
                    .and_then(toml::Value::as_array_mut);
                let overrides = overrides.into_iter().flatten();
                overrides
                    .filter_map(toml::Value::as_table_mut)
                    .for_each(drop_scheduling);
            }
        }
        tables.push((tool, table));
    }
    let digest = digest_of_tables(&tables, &workspace.root)?;
    Ok(format!("{name}, configuration {digest}"))
}

fn drop_scheduling(table: &mut toml::Table) {
    for name in ["test-threads", "threads-required", "retries"] {
        table.remove(name);
    }
}

/// The content of a declared program or file.
// @mara implements ADR-DECLARED-INPUTS
fn runtime(nextest: &Nextest, root: &Path, name: &str) -> Result<Value, ContextError> {
    if name.contains('/') {
        return file(&root.join(name));
    }
    let path = nextest.variable("PATH").unwrap_or_default();
    let program = std::env::split_paths(&path)
        .map(|directory| nextest.working_directory.join(directory).join(name))
        .find(|candidate| is_program(candidate));
    program.map_or_else(|| Ok(missing()), |program| file(&program))
}

fn is_program(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path)
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

fn missing() -> Value {
    Value::Text("missing".into())
}

fn file(path: &Path) -> Result<Value, ContextError> {
    match fs::metadata(path) {
        // Opening a pipe would wait for a writer.
        Ok(metadata) if !metadata.is_file() => {
            let source = io::Error::new(ErrorKind::InvalidInput, "it is not a regular file");
            Err(io_error(path)(source))
        }
        Ok(_) => File::open(path)
            .and_then(Value::digest_from)
            .map_err(io_error(path)),
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            Ok(missing())
        }
        Err(error) => Err(io_error(path)(error)),
    }
}

fn parse(path: &Path) -> Result<toml::Table, ContextError> {
    let text = fs::read_to_string(path).map_err(io_error(path))?;
    toml::from_str(&text).map_err(|error| ContextError::Manifest {
        path: path.into(),
        problem: error.to_string(),
    })
}

/// Tables sort their keys, so comments, order and layout do not count.
fn digest_of_tables(tables: &impl serde::Serialize, path: &Path) -> Result<Value, ContextError> {
    let text = serde_json::to_vec(tables).map_err(|error| ContextError::Manifest {
        path: path.into(),
        problem: error.to_string(),
    })?;
    Ok(Value::digest_of(text))
}

/// Cargo and nextest treat an empty variable like these as unset.
fn set(nextest: &Nextest, name: &str) -> Option<OsString> {
    nextest.variable(name).filter(|value| !value.is_empty())
}

fn assignments(nextest: &Nextest, wanted: impl Fn(&str) -> bool) -> Vec<String> {
    let variables = nextest.variables().into_iter();
    variables
        .filter(|(name, _)| name.to_str().is_some_and(&wanted))
        .map(|(name, value)| format!("{}={}", name.display(), value.display()))
        .collect()
}

fn or_none(text: String) -> String {
    if text.is_empty() { "none".into() } else { text }
}

fn first_line(text: &str) -> String {
    text.lines().next().unwrap_or_default().trim().to_owned()
}

fn run(name: &str, mut command: Command) -> Result<String, ContextError> {
    let failure = |problem: String| ContextError::Tool {
        command: name.into(),
        problem,
    };
    let output = command
        .output()
        .map_err(|error| failure(error.to_string()))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(failure(format!("{}: {}", output.status, stderr.trim())));
    }
    String::from_utf8(output.stdout).map_err(|error| failure(error.to_string()))
}

fn io_error(path: &Path) -> impl FnOnce(io::Error) -> ContextError {
    let path = path.to_path_buf();
    move |source| ContextError::Io { path, source }
}

impl fmt::Display for ContextError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, source } => write!(f, "cannot read {}: {source}", path.display()),
            Self::Tool { command, problem } => write!(f, "`{command}` failed: {problem}"),
            Self::Manifest { path, problem } => {
                write!(f, "cannot parse {}: {problem}", path.display())
            }
        }
    }
}

impl std::error::Error for ContextError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::Tool { .. } | Self::Manifest { .. } => None,
        }
    }
}
