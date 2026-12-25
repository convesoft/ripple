//! Finds the inputs of a requested suite without building it or listing its tests.
//!
//! Cargo and nextest decide which of several settings wins. Nothing here repeats those rules, since
//! a wrong guess would report a baseline as usable for a build that runs other code. Each value
//! lists every source that can decide it, as given. An edit to a setting that has no effect can
//! then make a baseline incompatible without need, which only costs time.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, ErrorKind};
use std::path::{Component, Path, PathBuf};

use rustix::fs::{Access, AtFlags, CWD, accessat};
use serde_json::{Map, Value as Json, json};

use super::{Context, InputName, Value};
use crate::build::wrapper::INSTRUMENTATION;
use crate::capabilities;
use crate::config::Workspace;
use crate::nextest::{Nextest, read_table, run};

/// An input that cannot be found out. It never stands for an absent one.
#[derive(Debug)]
pub struct ContextError(io::Error);

/// What decides one input, by the name of the option, variable or setting.
type Sources = Map<String, Json>;

struct Request<'a> {
    nextest: &'a Nextest,
    workspace: &'a Workspace,
    /// The reported root.
    root: &'a Path,
    /// Cargo's merged files and `--config` options. The environment is not part of it.
    config: Json,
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
        let request = Request {
            nextest,
            workspace,
            root,
            config: Json::Object(nextest.cargo_config()?),
        };
        let (versions, hosts) = request.compilers()?;
        let mut version = nextest.cargo();
        version.args(["nextest", "--version"]);
        let version = first_line(&run("cargo nextest --version", version)?.stdout);
        let executable = Path::new("/proc/self/exe");
        let build = capabilities::build_identifier().map_err(io_error(executable))?;

        let mut inputs = BTreeMap::from([
            (InputName::CollectorBuild, build),
            (
                InputName::Instrumentation,
                Value::Text(INSTRUMENTATION.into()),
            ),
            (InputName::Toolchain, request.toolchain(versions, &hosts)),
            (InputName::Nextest, Value::Text(version)),
            (InputName::Target, request.target(&hosts)?),
            (InputName::Manifests, request.manifests()?),
            (InputName::Lockfile, request.lockfile()?),
            (InputName::Packages, request.packages()),
            (InputName::Features, Value::Text(features(nextest))),
            (InputName::CompilerFlags, request.compiler_flags()),
            (InputName::CargoProfile, request.cargo_profile()),
            (InputName::NextestProfile, request.nextest_profile()?),
        ]);
        for name in &workspace.configuration.environment {
            let value = request.environment(name)?;
            inputs.insert(InputName::Environment(name.clone()), value);
        }
        for name in &workspace.configuration.runtime {
            let value = request.runtime(name)?;
            inputs.insert(InputName::Runtime(name.clone()), value);
        }
        Ok(Self(inputs))
    }
}

impl Request<'_> {
    /// The version and host of every compiler that a setting names, or of the default one.
    fn compilers(&self) -> Result<(BTreeSet<String>, BTreeSet<String>), ContextError> {
        let directory = &self.nextest.working_directory;
        let mut programs = Vec::new();
        for name in ["RUSTC", "CARGO_BUILD_RUSTC"] {
            programs.extend(
                self.nextest
                    .variable(name)
                    .map(|path| (path, directory.clone())),
            );
        }
        if let Some(path) = self.config["build"]["rustc"].as_str() {
            let base = self.base_of(path, "build.rustc", path.contains('/'))?;
            programs.push((path.into(), base));
        }
        if programs.is_empty() {
            programs.push(("rustc".into(), directory.clone()));
        }
        let (mut versions, mut hosts) = (BTreeSet::new(), BTreeSet::new());
        for (program, base) in programs {
            // A name without a slash is a program on `PATH`.
            let program = if program.as_encoded_bytes().contains(&b'/') {
                base.join(program).into()
            } else {
                program
            };
            let mut command = self.nextest.program(&program);
            command.arg("-vV");
            let name = format!("{} -vV", program.display());
            let output = run(&name, command)?.stdout;
            let text = String::from_utf8_lossy(&output);
            let host = text.lines().find_map(|line| line.strip_prefix("host: "));
            let host = host.ok_or_else(|| io::Error::other(format!("{name} names no host")))?;
            versions.insert(first_line(&output));
            hosts.insert(host.to_owned());
        }
        Ok((versions, hosts))
    }

    fn toolchain(&self, versions: BTreeSet<String>, hosts: &BTreeSet<String>) -> Value {
        let mut sources = self.variables(|name| {
            matches!(
                name,
                "RUSTC"
                    | "RUSTC_WRAPPER"
                    | "RUSTC_WORKSPACE_WRAPPER"
                    | "RUSTC_BOOTSTRAP"
                    | "CARGO_BUILD_RUSTC"
                    | "CARGO_BUILD_RUSTC_WRAPPER"
                    | "CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER"
            ) || target_variable(name, &["_LINKER", "_RUNNER"])
        });
        sources.extend(self.settings("build", |name| {
            matches!(name, "rustc" | "rustc-wrapper" | "rustc-workspace-wrapper")
        }));
        sources.extend(self.target_settings(|name| matches!(name, "linker" | "runner")));
        for (name, value) in &mut sources {
            // The command of a runner can hold credentials.
            if name.ends_with("_RUNNER") || name.ends_with(".runner") {
                let digest = Value::digest_of(self.portable(value.take()).to_string());
                *value = digest.to_string().into();
            }
        }
        sources.insert("version".into(), json!(versions));
        sources.insert("host".into(), json!(hosts));
        self.text(sources)
    }

    /// Naming the host as the target changes a build, because Cargo then stops passing the
    /// compiler flags to build scripts.
    fn target(&self, hosts: &BTreeSet<String>) -> Result<Value, ContextError> {
        let directory = &self.nextest.working_directory;
        let mut sources = Sources::new();
        let given = [
            ("--target", self.nextest.option_values("--target")),
            (
                "CARGO_BUILD_TARGET",
                Vec::from_iter(self.nextest.variable("CARGO_BUILD_TARGET")),
            ),
        ];
        for (name, targets) in given {
            let targets = targets.iter().map(|target| target_name(target, directory));
            let targets = targets.collect::<Result<Vec<_>, _>>()?;
            if !targets.is_empty() {
                sources.insert(name.into(), json!(targets));
            }
        }
        let setting = &self.config["build"]["target"];
        let configured = match setting {
            Json::Array(targets) => targets.iter().collect(),
            Json::Null => vec![],
            target => vec![target],
        };
        let mut targets = Vec::new();
        for target in configured.into_iter().filter_map(Json::as_str) {
            let base = self.base_of(target, "build.target", target.ends_with(".json"))?;
            targets.push(target_name(OsStr::new(target), &base)?);
        }
        if !targets.is_empty() {
            sources.insert("build.target".into(), json!(targets));
        }
        sources.insert("host".into(), json!(hosts));
        Ok(self.text(sources))
    }

    /// One digest over the parsed manifests of all local packages, inside the workspace or not.
    fn manifests(&self) -> Result<Value, ContextError> {
        // A patch adds a path dependency that no package lists.
        let workspace = read_table(&self.workspace.root.join("Cargo.toml"))?;
        let mut tables: Vec<_> = workspace.get("replace").into_iter().collect();
        let registries = workspace.get("patch").and_then(toml::Value::as_table);
        tables.extend(registries.into_iter().flat_map(toml::Table::values));
        let patched = tables
            .into_iter()
            .filter_map(toml::Value::as_table)
            .flat_map(toml::Table::values)
            .filter_map(|dependency| dependency.get("path")?.as_str())
            .map(|path| self.workspace.root.join(path));
        let paths = self
            .workspace
            .manifests(self.nextest, patched)
            .map_err(io::Error::other)?;

        let mut manifests = Sources::new();
        for path in paths {
            let mut manifest = read_table(&path)?;
            // Cargo ignores these when it builds. Ripple's own configuration is in one of them.
            for table in ["package", "workspace"] {
                if let Some(toml::Value::Table(table)) = manifest.get_mut(table) {
                    table.remove("metadata");
                }
            }
            let name = relative(self.root, &path);
            manifests.insert(text_of(name.as_os_str()), json!(manifest));
        }
        // Cargo's configuration can replace dependencies too.
        for name in ["patch", "paths"] {
            if let Some(setting) = self.config.get(name) {
                manifests.insert(format!("config {name}"), self.portable(setting.clone()));
            }
        }
        Ok(digest_of(manifests))
    }

    fn lockfile(&self) -> Result<Value, ContextError> {
        match read_table(&self.workspace.root.join("Cargo.lock")) {
            Ok(table) => Ok(digest_of(table)),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(missing()),
            Err(error) => Err(error.into()),
        }
    }

    /// Cargo unifies the features of the packages it builds together.
    fn packages(&self) -> Value {
        let mut sources = Sources::new();
        for name in ["--package", "--exclude"] {
            let values = self.nextest.option_values(name);
            if !values.is_empty() {
                let values: BTreeSet<_> = values.iter().map(|value| text_of(value)).collect();
                sources.insert(name.into(), json!(values));
            }
        }
        if self.nextest.has_flag("--workspace") || self.nextest.has_flag("--all") {
            sources.insert("--workspace".into(), true.into());
        }
        if !sources.contains_key("--package") && !sources.contains_key("--workspace") {
            let members = &self.workspace.default_members;
            sources.insert("default-members".into(), json!(members));
        }
        self.text(sources)
    }

    /// Which `target` tables apply takes a compiler call to decide, so name them all. They can
    /// also hold what a build script would print.
    fn compiler_flags(&self) -> Value {
        let mut sources = self.variables(|name| {
            matches!(name, "RUSTFLAGS" | "CARGO_BUILD_RUSTFLAGS")
                || target_variable(name, &["_RUSTFLAGS"])
        });
        if let Some(flags) = self.nextest.variable("CARGO_ENCODED_RUSTFLAGS") {
            let flags = text_of(&flags);
            let flags: Vec<_> = flags.split('\x1f').collect();
            sources.insert("CARGO_ENCODED_RUSTFLAGS".into(), json!(flags));
        }
        sources.extend(self.settings("build", |name| name == "rustflags"));
        sources.extend(self.target_settings(|name| !matches!(name, "linker" | "runner")));
        if let Some(features) = self.config.get("unstable") {
            sources.insert("unstable".into(), features.clone());
        }
        if sources.is_empty() {
            return Value::Text("none".into());
        }
        self.text(sources)
    }

    /// The manifests hold the settings of the profile. This adds what overrides them.
    fn cargo_profile(&self) -> Value {
        let mut sources = self.variables(|name| name.starts_with("CARGO_PROFILE_"));
        let mut names = self.nextest.option_values("--cargo-profile");
        if self.nextest.has_flag("--release") {
            names.push("release".into());
        }
        if names.is_empty() {
            names.push("test".into());
        }
        let names: Vec<_> = names.iter().map(|name| text_of(name)).collect();
        sources.insert("name".into(), json!(names));
        if let Some(profiles) = self.config.get("profile") {
            sources.insert("profile".into(), profiles.clone());
        }
        self.text(sources)
    }

    /// The name of the profile and a digest of the files that define it, without what only changes
    /// how many tests run at once or how often.
    fn nextest_profile(&self) -> Result<Value, ContextError> {
        let config = self.nextest.nextest_config(&self.workspace.root)?;
        let layers = config.layers.into_iter().filter_map(|mut layer| {
            drop_scheduling(&mut layer.table);
            (!layer.table.is_empty()).then(|| json!([layer.tool, layer.table]))
        });
        let layers: Vec<_> = layers.collect();
        let mut sources = Sources::new();
        sources.insert("name".into(), text_of(&config.profile).into());
        if !layers.is_empty() {
            let digest = digest_of(layers).to_string();
            sources.insert("configuration".into(), digest.into());
        }
        Ok(self.text(sources))
    }

    /// A test sees the variable of the process or the one in Cargo's `[env]` table.
    // @mara implements ADR-DECLARED-INPUTS
    fn environment(&self, name: &str) -> Result<Value, ContextError> {
        let given = self.nextest.variable(name);
        let given = given.map(|value| Value::digest_of(value.as_encoded_bytes()));
        let Some((value, entry)) = self.configured_variable(name)? else {
            return Ok(given.unwrap_or_else(|| Value::Text("unset".into())));
        };
        let given = given.map(|digest| digest.to_string());
        Ok(digest_of(self.portable(json!([given, value, entry]))))
    }

    /// The value that Cargo's `[env]` table gives a variable, and the whole entry.
    fn configured_variable(&self, name: &str) -> Result<Option<(String, &Json)>, ContextError> {
        let Some(entry) = self.config["env"].get(name) else {
            return Ok(None);
        };
        let value = entry.get("value").unwrap_or(entry);
        let mut value = value.as_str().unwrap_or_default().to_owned();
        if entry["relative"] == true {
            let base = self.nextest.config_base(&format!("env.{name}.value"))?;
            value = text_of(base.join(value).as_os_str());
        }
        Ok(Some((value, entry)))
    }

    /// The content of a declared program or file.
    // @mara implements ADR-DECLARED-INPUTS
    fn runtime(&self, name: &str) -> Result<Value, ContextError> {
        if name.contains('/') {
            return file(&self.root.join(name));
        }
        let given = self.program_on(&self.nextest.variable("PATH").unwrap_or_default(), name)?;
        let Some((path, entry)) = self.configured_variable("PATH")? else {
            return Ok(given);
        };
        // Cargo decides which of the two paths a test sees.
        let other = self.program_on(OsStr::new(&path), name)?;
        let values = [given, other].map(|value| value.to_string());
        Ok(digest_of(json!([values, entry["force"]])))
    }

    /// The content of the program that the system would start from this search path.
    fn program_on(&self, path: &OsStr, name: &str) -> Result<Value, ContextError> {
        let program = std::env::split_paths(path)
            .map(|directory| self.nextest.working_directory.join(directory).join(name))
            .find(|candidate| is_program(candidate));
        program.map_or_else(|| Ok(missing()), |program| file(&program))
    }

    fn variables(&self, wanted: impl Fn(&str) -> bool) -> Sources {
        let variables = self.nextest.variables().into_iter();
        variables
            .filter_map(|(name, value)| Some((name.into_string().ok()?, value)))
            .filter(|(name, _)| wanted(name))
            .map(|(name, value)| (name, text_of(&value).into()))
            .collect()
    }

    /// The settings of one table in Cargo's configuration.
    fn settings(&self, table: &str, wanted: impl Fn(&str) -> bool) -> Sources {
        let settings = self.config.get(table).and_then(Json::as_object);
        let settings = settings.into_iter().flatten();
        settings
            .filter(|(name, _)| wanted(name))
            .map(|(name, value)| (format!("{table}.{name}"), value.clone()))
            .collect()
    }

    /// The settings of every `target` table, whether or not it applies.
    fn target_settings(&self, wanted: impl Fn(&str) -> bool) -> Sources {
        let mut sources = Sources::new();
        for (target, table) in self.config["target"].as_object().into_iter().flatten() {
            for (name, value) in table.as_object().into_iter().flatten() {
                if wanted(name) {
                    sources.insert(format!("target.{target}.{name}"), value.clone());
                }
            }
        }
        sources
    }

    /// Where a path in Cargo's configuration starts from. A name has no such place.
    fn base_of(&self, value: &str, setting: &str, is_path: bool) -> Result<PathBuf, ContextError> {
        if is_path && !Path::new(value).is_absolute() {
            return Ok(self.nextest.config_base(setting)?);
        }
        Ok(self.nextest.working_directory.clone())
    }

    fn text(&self, sources: Sources) -> Value {
        Value::Text(self.portable(Json::Object(sources)).to_string())
    }

    /// Replace the reported root in every string, so equal checkouts in two places agree.
    fn portable(&self, value: Json) -> Json {
        match value {
            Json::String(text) => match self.root.to_str() {
                Some(root) => replace_root(&text, root).into(),
                None => text.into(),
            },
            Json::Array(values) => values
                .into_iter()
                .map(|value| self.portable(value))
                .collect(),
            Json::Object(fields) => {
                let fields = fields.into_iter();
                let fields = fields.map(|(name, value)| (name, self.portable(value)));
                Json::Object(fields.collect())
            }
            other => other,
        }
    }
}

/// Put `<root>` in place of `root` wherever it starts a path.
fn replace_root(text: &str, root: &str) -> String {
    let mut result = String::new();
    let mut rest = text;
    while let Some(start) = rest.find(root) {
        let (before, found) = rest.split_at(start);
        let after = &found[root.len()..];
        result.push_str(before);
        // `/mnt/home/ws` and `/home/ws-2` do not hold `/home/ws`. `-L/home/ws/lib` does.
        let is_delimiter = |c: char| c.is_whitespace() || "=:,;\"'".contains(c);
        let word = result.rsplit(is_delimiter).next().unwrap_or_default();
        let whole = !word.contains('/')
            && after
                .chars()
                .next()
                .is_none_or(|c| c == '/' || is_delimiter(c));
        result.push_str(if whole { "<root>" } else { root });
        rest = after;
    }
    result + rest
}

/// `path` as seen from `root`. Both are canonical.
fn relative(root: &Path, path: &Path) -> PathBuf {
    let shared = root.components().zip(path.components());
    let shared = shared.take_while(|(one, other)| one == other).count();
    let up = root.components().skip(shared).map(|_| Component::ParentDir);
    up.chain(path.components().skip(shared)).collect()
}

/// `CARGO_TARGET_<triple>_<setting>`
fn target_variable(name: &str, settings: &[&str]) -> bool {
    name.starts_with("CARGO_TARGET_") && settings.iter().any(|setting| name.ends_with(setting))
}

/// A target as given, with the content of a specification of the user's own.
fn target_name(target: &OsStr, base: &Path) -> Result<String, ContextError> {
    let name = text_of(target);
    if Path::new(target).extension() != Some(OsStr::new("json")) {
        return Ok(name);
    }
    Ok(format!("{name} {}", file(&base.join(target))?))
}

fn features(nextest: &Nextest) -> String {
    let mut features = BTreeSet::new();
    for list in nextest.option_values("--features") {
        let list = list.to_string_lossy();
        let names = list.split([',', ' ']).filter(|name| !name.is_empty());
        features.extend(names.map(str::to_owned));
    }
    let base = if nextest.has_flag("--all-features") {
        return "all".into();
    } else if nextest.has_flag("--no-default-features") {
        "none"
    } else {
        "default"
    };
    let names = std::iter::once(base.to_owned()).chain(features);
    names.collect::<Vec<_>>().join(", ")
}

/// Drop what only decides when and how often a test runs, and every table that this leaves empty.
fn drop_scheduling(config: &mut toml::Table) {
    let empty = |value: &toml::Value| value.as_table().is_some_and(toml::Table::is_empty);
    if let Some(toml::Value::Table(groups)) = config.get_mut("test-groups") {
        for (_, group) in groups.iter_mut() {
            if let Some(group) = group.as_table_mut() {
                group.remove("max-threads");
            }
        }
        groups.retain(|_, group| !empty(group));
    }
    if let Some(toml::Value::Table(profiles)) = config.get_mut("profile") {
        for (_, profile) in profiles.iter_mut() {
            let Some(profile) = profile.as_table_mut() else {
                continue;
            };
            drop_retries_and_threads(profile);
            if let Some(toml::Value::Array(overrides)) = profile.get_mut("overrides") {
                overrides.retain_mut(|item| {
                    let Some(item) = item.as_table_mut() else {
                        return true;
                    };
                    drop_retries_and_threads(item);
                    // The rest only says where the override applies.
                    item.keys().any(|key| key != "filter" && key != "platform")
                });
                if overrides.is_empty() {
                    profile.remove("overrides");
                }
            }
        }
        profiles.retain(|_, profile| !empty(profile));
    }
    config.retain(|_, value| !empty(value));
}

fn drop_retries_and_threads(table: &mut toml::Table) {
    for name in ["test-threads", "threads-required", "retries"] {
        table.remove(name);
    }
}

/// Whether the system would let this user start the file.
fn is_program(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|metadata| metadata.is_file())
        && accessat(CWD, path, Access::EXEC_OK, AtFlags::EACCESS).is_ok()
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

/// Tables sort their keys, so comments, order, layout and line endings of a file do not count.
fn digest_of(value: impl serde::Serialize) -> Value {
    Value::digest_of(json!(value).to_string())
}

/// Text that differs for any two values, even if they are not UTF-8.
fn text_of(value: &OsStr) -> String {
    value
        .to_str()
        .map_or_else(|| format!("{value:?}"), Into::into)
}

fn first_line(output: &[u8]) -> String {
    let text = String::from_utf8_lossy(output);
    text.lines().next().unwrap_or_default().trim().to_owned()
}

fn io_error(path: &Path) -> impl FnOnce(io::Error) -> ContextError {
    let path = path.display().to_string();
    move |error| io::Error::new(error.kind(), format!("cannot read {path}: {error}")).into()
}

impl From<io::Error> for ContextError {
    fn from(error: io::Error) -> Self {
        Self(error)
    }
}

impl fmt::Display for ContextError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl std::error::Error for ContextError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.0.source()
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{relative, replace_root};

    #[test]
    fn only_paths_below_the_root_lose_it() {
        let cases = [
            ("/home/ws", "<root>"),
            ("-L/home/ws/lib --cfg a", "-L<root>/lib --cfg a"),
            ("native=/home/ws:/home/ws/b", "native=<root>:<root>/b"),
            ("/home/ws-2 /mnt/home/ws", "/home/ws-2 /mnt/home/ws"),
        ];
        for (text, expected) in cases {
            assert_eq!(replace_root(text, "/home/ws"), expected);
        }
        let path = |path| relative(Path::new("/home/ws"), Path::new(path));
        assert_eq!(path("/home/ws/a/Cargo.toml"), Path::new("a/Cargo.toml"));
        assert_eq!(path("/home/b/Cargo.toml"), Path::new("../b/Cargo.toml"));
    }
}
