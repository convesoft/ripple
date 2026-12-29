//! Finds the inputs of a requested suite without building it or listing its tests.
//!
//! Cargo and nextest decide which of several settings wins. Nothing here repeats those rules, since
//! a wrong guess would report a baseline as usable for a build that runs other code. Each value
//! lists every source that can decide it, as given. What no other input holds goes into
//! [`InputName::Options`] or [`InputName::CargoConfiguration`]. A setting that has no effect can
//! then make a baseline incompatible without need, which only costs time.
//!
//! A value is readable only if Ripple knows its option or setting by name and knows that it holds
//! no secret. Any other is a digest beside the readable name of what sets it.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Component, Path, PathBuf};

use rustix::fs::{Access, AtFlags, CWD, accessat};
use serde::{Serialize, Serializer};
use serde_json::{Map, Value as Json, json};

use super::settings::{Settings, is_target_field};
use super::{Context, InputName, Value};
use crate::build::wrapper::INSTRUMENTATION;
use crate::capabilities;
use crate::config::{LocalPackage, LocalPackages, Workspace, real, without_dots};
use crate::items::SourcePath;
use crate::nextest::{Nextest, open_file, read_table, run};

/// An input that cannot be found out. It never stands for an absent one.
#[derive(Debug)]
pub struct ContextError(io::Error);

/// The context with what finding it tells about the checkout.
#[derive(Clone, Debug)]
pub struct CurrentInputs {
    pub context: Context,
    /// Every file below the reported root that the context read, or found absent. An equal context
    /// accounts for any change to one of them. It does not for a declared `runtime` file, whose
    /// digest leaves out the executable bit, so none is here.
    pub files: BTreeSet<SourcePath>,
    pub packages: LocalPackages,
}

/// What decides one input, by the name of the option, variable or setting.
type Sources = Map<String, Json>;

struct Request<'a> {
    nextest: &'a Nextest,
    workspace: &'a Workspace,
    /// The reported root.
    root: &'a Path,
    /// Every Cargo setting that no input holds yet.
    settings: Settings,
    /// The files read so far, as named.
    files: RefCell<BTreeSet<PathBuf>>,
}

impl Context {
    /// The context alone. See [`CurrentInputs::read`].
    pub fn current(
        nextest: &Nextest,
        workspace: &Workspace,
        root: &Path,
        script_variables: &BTreeSet<String>,
    ) -> Result<Self, ContextError> {
        CurrentInputs::read(nextest, workspace, root, script_variables)
            .map(|current| current.context)
    }
}

impl CurrentInputs {
    /// The inputs that a collection of `nextest` would record now.
    ///
    /// Pass the user's own request, since an instrumented build adds options of its own. `root` is
    /// the reported root. A missing lockfile is an input too, and a build creates it.
    ///
    /// Nothing here builds, so `script_variables` holds the names that the build scripts gave in the
    /// build to compare with.
    // @mara implements REQ-CONTEXT
    // @mara implements ADR-CONTEXT-INPUTS
    // @mara implements ADR-CHANGE-EFFECTS
    pub fn read(
        nextest: &Nextest,
        workspace: &Workspace,
        root: &Path,
        script_variables: &BTreeSet<String>,
    ) -> Result<Self, ContextError> {
        nextest.require_own_build()?;
        let mut request = Request {
            nextest,
            workspace,
            root,
            settings: Settings::read(nextest)?,
            files: RefCell::default(),
        };
        let configuration = std::mem::take(&mut request.settings.files);
        request.files.borrow_mut().extend(configuration);
        request.note_configuration();
        let (toolchain, hosts) = request.toolchain()?;
        let mut version = nextest.cargo();
        version.args(["nextest", "--version"]);
        let version = first_line(&run("cargo nextest --version", version)?.stdout);
        let executable = Path::new("/proc/self/exe");
        let build = capabilities::build_identifier().map_err(io_error(executable))?;

        let (manifests, packages) = request.manifests()?;
        let mut inputs = BTreeMap::from([
            (InputName::CollectorBuild, build),
            (
                InputName::Instrumentation,
                Value::Text(INSTRUMENTATION.into()),
            ),
            (InputName::Toolchain, toolchain),
            (InputName::Nextest, Value::Text(version)),
            (InputName::Target, request.target(&hosts)?),
            (InputName::Manifests, manifests),
            (InputName::Lockfile, request.lockfile()?),
            (InputName::Packages, request.packages()),
            (InputName::Features, request.features()),
            (InputName::CompilerFlags, request.compiler_flags()),
            (InputName::CargoProfile, request.cargo_profile()),
            (InputName::NextestProfile, request.nextest_profile()?),
        ]);
        for name in &workspace.configuration.environment {
            let value = request.environment(name);
            inputs.insert(InputName::Environment(name.clone()), value);
        }
        for name in script_variables {
            let value = request.script_environment(name);
            inputs.insert(InputName::ScriptEnvironment(name.clone()), value);
        }
        for name in &workspace.configuration.runtime {
            let value = request.runtime(name)?;
            inputs.insert(InputName::Runtime(name.clone()), value);
        }
        // @mara implements ADR-BUILT-FILES
        for name in &workspace.configuration.built {
            let value = Value::Text("declared".into());
            inputs.insert(InputName::Built(name.clone()), value);
        }
        inputs.insert(InputName::Options, request.options()?);
        // Whatever is left.
        let mut rest = request.settings.take(|_| true);
        request.hide(&mut rest, |_| false);
        inputs.insert(InputName::CargoConfiguration, request.text_or(rest, "none"));
        let files = request.files.into_inner();
        let mut files: BTreeSet<_> = files.iter().flat_map(|path| below(root, path)).collect();
        // The digest of a declared file leaves out its executable bit, so the context does not
        // explain a change to it, whatever else reads the file.
        for (_, path) in workspace.configuration.runtime_paths(root) {
            for path in below(root, &path) {
                files.remove(&path);
            }
        }
        Ok(Self {
            context: Context(inputs),
            files,
            packages,
        })
    }
}

impl Request<'_> {
    fn note(&self, path: &Path) {
        self.files.borrow_mut().insert(path.into());
    }

    /// Cargo names only the configuration files that set something. It also reads the others in the
    /// requested directory and above.
    fn note_configuration(&self) {
        let directory = real(&self.nextest.working_directory);
        let inside = directory
            .ancestors()
            .take_while(|directory| directory.starts_with(self.root));
        let files = inside.flat_map(|directory| {
            [".cargo/config.toml", ".cargo/config"].map(|name| directory.join(name))
        });
        // A link could lead to a file that a test reads, and that file would count as read here.
        let is_file =
            |path: &PathBuf| fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_file());
        files.filter(is_file).for_each(|path| self.note(&path));
    }

    /// The digest of a file, or `missing`.
    fn file(&self, path: &Path) -> Result<Value, ContextError> {
        self.note(path);
        file(path)
    }

    /// Every setting that names a tool, with the version and host of each compiler. Also returns
    /// the hosts.
    fn toolchain(&mut self) -> Result<(Value, BTreeSet<String>), ContextError> {
        let mut sources = self.settings.take(|name| {
            let ends = |ends: &[&str]| ends.iter().any(|end| name.ends_with(end));
            name.starts_with("RUSTC")
                || name.starts_with("CARGO_BUILD_RUSTC")
                || name.starts_with("build.rustc")
                || name.starts_with("CARGO_TARGET_") && ends(&["_LINKER", "_RUNNER"])
                || is_target_field(name, "linker")
                || is_target_field(name, "runner")
        });
        let named = ["RUSTC", "CARGO_BUILD_RUSTC", "build.rustc"];
        let mut programs: Vec<_> = named
            .iter()
            .filter_map(|name| sources.get(*name)?.as_str())
            .collect();
        if programs.is_empty() {
            programs.push("rustc");
        }
        let (mut versions, mut hosts) = (BTreeSet::new(), BTreeSet::new());
        for program in programs {
            let mut command = self.nextest.program(program.as_ref());
            command.arg("-vV");
            let name = format!("{program} -vV");
            let output = run(&name, command)?.stdout;
            let text = String::from_utf8_lossy(&output);
            let host = text.lines().find_map(|line| line.strip_prefix("host: "));
            let host = host.ok_or_else(|| io::Error::other(format!("{name} names no host")))?;
            versions.insert(first_line(&output));
            hosts.insert(host.to_owned());
        }
        // A wrapper outside the checkout, such as a compiler cache, has another place on each
        // machine, so its file name stands for it. Inside the checkout the place tells two apart.
        for (name, value) in &mut sources {
            let is_wrapper = matches!(
                name.strip_prefix("CARGO_BUILD_").unwrap_or(name),
                "RUSTC_WRAPPER"
                    | "RUSTC_WORKSPACE_WRAPPER"
                    | "build.rustc-wrapper"
                    | "build.rustc-workspace-wrapper"
            );
            // A directory is no program, and its name would hide that.
            let text = value.as_str().filter(|text| !text.ends_with('/'));
            let path = text.map(Path::new).filter(|path| path.is_absolute());
            let outside = path.filter(|path| !self.is_inside(path));
            if let (true, Some(file)) = (is_wrapper, outside.and_then(Path::file_name)) {
                *value = text_of(file).into();
            }
        }
        // These name one program. The command of a runner has arguments.
        self.hide(&mut sources, |name| {
            matches!(
                name.strip_prefix("CARGO_BUILD_").unwrap_or(name),
                "RUSTC"
                    | "RUSTC_WRAPPER"
                    | "RUSTC_WORKSPACE_WRAPPER"
                    | "build.rustc"
                    | "build.rustc-wrapper"
                    | "build.rustc-workspace-wrapper"
            ) || name.starts_with("CARGO_TARGET_") && name.ends_with("_LINKER")
                || is_target_field(name, "linker")
        });
        // Cargo decides how the compiler is called, and a setting can name another Cargo.
        let mut cargo = self.nextest.cargo();
        cargo.arg("-V");
        let cargo = first_line(&run("cargo -V", cargo)?.stdout);
        sources.insert("cargo".into(), json!(cargo));
        sources.insert("version".into(), json!(versions));
        sources.insert("host".into(), json!(hosts));
        Ok((self.text(sources), hosts))
    }

    /// Naming the host as the target changes a build, because Cargo then stops passing the
    /// compiler flags to build scripts.
    fn target(&mut self, hosts: &BTreeSet<String>) -> Result<Value, ContextError> {
        let mut sources = self
            .settings
            .take(|name| matches!(name, "CARGO_BUILD_TARGET" | "build.target"));
        let given = self.nextest.option_values("--target");
        if !given.is_empty() {
            let given = given.iter().map(|target| text_of(target));
            sources.insert("--target".into(), given.collect());
        }
        for value in sources.values_mut() {
            let targets = match value {
                Json::Array(targets) => targets.as_mut_slice(),
                target => std::slice::from_mut(target),
            };
            for target in targets {
                let name = target.as_str().unwrap_or_default();
                // The content of a specification of the user's own counts too.
                if name.ends_with(".json") {
                    let path = self.nextest.working_directory.join(name);
                    *target = format!("{name} {}", self.file(&path)?).into();
                }
            }
        }
        sources.insert("host".into(), json!(hosts));
        Ok(self.text(sources))
    }

    /// One digest over the parsed manifests of all local packages, inside the workspace or not. Also
    /// returns those packages.
    fn manifests(&mut self) -> Result<(Value, LocalPackages), ContextError> {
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
        // So does Cargo's configuration.
        let settings = self
            .settings
            .take(|name| name == "paths" || name.starts_with("patch."));
        let overrides = settings.get("paths").and_then(Json::as_array);
        let overrides = overrides.into_iter().flatten().filter_map(Json::as_str);
        // Cargo resolves these without looking at symbolic links, unlike a program.
        let overrides = overrides.map(|path| without_dots(path.as_ref()));
        let mut replaced = packages_below(overrides.collect());
        let patches = settings
            .iter()
            .filter(|(name, _)| name.starts_with("patch.") && name.ends_with(".path"));
        replaced.extend(patches.filter_map(|(_, path)| path.as_str().map(PathBuf::from)));
        let local = self
            .workspace
            .local_code(self.nextest, patched.chain(replaced))
            .map_err(io::Error::other)?;

        let mut manifests = Sources::new();
        for path in local.manifests {
            self.note(&path);
            let mut manifest = read_table(&path)?;
            // Cargo ignores these when it builds. Ripple's own configuration is in one of them.
            for table in ["package", "project", "workspace"] {
                if let Some(toml::Value::Table(table)) = manifest.get_mut(table) {
                    table.remove("metadata");
                }
            }
            let name = relative(self.root, &path);
            manifests.insert(text_of(name.as_os_str()), json!(manifest));
        }
        let settings = self.portable(Json::Object(settings));
        manifests.insert("configuration".into(), settings);
        let packages = local.packages.into_iter().map(|(directory, package)| {
            let directories = |paths: &BTreeSet<PathBuf>| {
                let paths = paths.iter().map(|path| relative(self.root, path));
                paths.collect()
            };
            let compile_time = package.compile_time.iter();
            let package = LocalPackage {
                dependencies: directories(&package.dependencies),
                normal: directories(&package.normal),
                build: directories(&package.build),
                compile_time: compile_time
                    .flat_map(|path| below(self.root, path))
                    .map(|path| path.as_path().to_owned())
                    .collect(),
                ..package
            };
            (relative(self.root, &directory), package)
        });
        let packages = LocalPackages(packages.collect());
        Ok((digest_of(manifests), packages))
    }

    fn lockfile(&self) -> Result<Value, ContextError> {
        let path = self.workspace.root.join("Cargo.lock");
        self.note(&path);
        match read_table(&path) {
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
        // The old resolver applies the feature options to the current package and enables what that
        // package asks of its dependencies, even if the request names only other packages.
        let directory = self.directory();
        sources.insert("directory".into(), text_of(directory.as_os_str()).into());
        self.text(sources)
    }

    fn features(&self) -> Value {
        let mut sources = Sources::new();
        for name in ["--all-features", "--no-default-features"] {
            if self.nextest.has_flag(name) {
                sources.insert(name.into(), true.into());
            }
        }
        let lists = self.nextest.option_values("--features");
        let lists: Vec<_> = lists.iter().map(|list| text_of(list)).collect();
        let names = lists.iter().flat_map(|list| list.split([',', ' ']));
        let names: BTreeSet<_> = names.filter(|name| !name.is_empty()).collect();
        if !names.is_empty() {
            sources.insert("--features".into(), json!(names));
        }
        self.text_or(sources, "default")
    }

    /// Where the manifest that Cargo starts from lies, as seen from the reported root.
    fn directory(&self) -> PathBuf {
        let start = &self.nextest.working_directory;
        let given = self.nextest.option_values("--manifest-path").pop();
        let directory = match given {
            Some(path) => start.join(path).parent().map(real),
            None => {
                let start = real(start);
                let mut above = start.ancestors();
                let found = above.find(|directory| directory.join("Cargo.toml").exists());
                found.map(Path::to_owned)
            }
        };
        relative(self.root, &directory.unwrap_or_else(|| real(start)))
    }

    /// Which `target` tables apply takes a compiler call to decide, so name them all.
    fn compiler_flags(&mut self) -> Value {
        let mut sources = self.settings.take(|name| {
            let below = |tables: &[&str]| tables.iter().any(|table| name.starts_with(table));
            [
                "RUSTFLAGS",
                "CARGO_ENCODED_RUSTFLAGS",
                "CARGO_BUILD_RUSTFLAGS",
            ]
            .contains(&name)
                || below(&["CARGO_TARGET_", "CARGO_PROFILE_"]) && name.ends_with("_RUSTFLAGS")
                || name == "build.rustflags"
                || is_target_field(name, "rustflags")
                || name.starts_with("profile.") && name.ends_with(".rustflags")
        });
        if let Some(Json::String(flags)) = sources.get_mut("CARGO_ENCODED_RUSTFLAGS") {
            let flags: Vec<_> = flags.split('\x1f').map(str::to_owned).collect();
            sources.insert("CARGO_ENCODED_RUSTFLAGS".into(), json!(flags));
        }
        self.text_or(sources, "none")
    }

    /// Every option that Ripple does not know, such as `-Z`, and every `--config`. The merged
    /// configuration does not tell whether `--config` or a file set a value, but a variable
    /// overrides only the file.
    fn options(&self) -> Result<Value, ContextError> {
        let mut options = Vec::new();
        for option in self.nextest.other_options() {
            let mut text = text_of(&option.name);
            if !option.values.is_empty() {
                let values = option.values.iter().map(|value| text_of(value)).collect();
                text += &format!(" {}", self.digest(values));
            }
            options.push(text);
        }
        for argument in self.nextest.option_values("--config") {
            let tables = self.config_tables(&argument)?;
            let digest = self.digest(json!([text_of(&argument), tables]));
            options.push(format!("--config {digest}"));
        }
        if options.is_empty() {
            return Ok(Value::Text("none".into()));
        }
        Ok(Value::Text(json!(options).to_string()))
    }

    /// The table that a `--config` argument holds or names, and every table that it includes. Cargo
    /// has read them all before, so none includes itself.
    fn config_tables(&self, argument: &OsStr) -> io::Result<Vec<toml::Table>> {
        let directory = &self.nextest.working_directory;
        let file = directory.join(argument);
        let (mut tables, mut pending) = (Vec::new(), Vec::new());
        let mut add = |table: toml::Table, directory: &Path, pending: &mut Vec<PathBuf>| {
            let includes = table.get("include").and_then(toml::Value::as_array);
            for include in includes.into_iter().flatten() {
                let path = include.get("path").unwrap_or(include).as_str();
                pending.extend(path.map(|path| directory.join(path)));
            }
            tables.push(table);
        };
        if !argument.is_empty() && file.exists() {
            pending.push(file);
        } else {
            let table = argument.to_str().and_then(|text| toml::from_str(text).ok());
            add(table.unwrap_or_default(), directory, &mut pending);
        }
        while let Some(path) = pending.pop() {
            self.note(&path);
            match read_table(&path) {
                Ok(table) => add(table, path.parent().unwrap_or(directory), &mut pending),
                // An include can be optional.
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        Ok(tables)
    }

    /// The manifests hold the settings of the profile. This adds what overrides them.
    fn cargo_profile(&mut self) -> Value {
        let mut sources = self
            .settings
            .take(|name| name.starts_with("CARGO_PROFILE_") || name.starts_with("profile."));
        self.hide(&mut sources, |_| false);
        let mut names = self.nextest.option_values("--cargo-profile");
        if self.nextest.has_flag("--release") {
            names.push("release".into());
        }
        if names.is_empty() {
            names.push("test".into());
        }
        let names: Vec<_> = names.iter().map(|name| text_of(name)).collect();
        sources.insert("name".into(), json!(names));
        self.text(sources)
    }

    /// The name of the profile and a digest of the files that define it, without what only changes
    /// how many tests run at once, how often, or what the JUnit report holds.
    // @mara implements ADR-CONTEXT-INPUTS
    fn nextest_profile(&self) -> Result<Value, ContextError> {
        let config = self.nextest.nextest_config(&self.workspace.root)?;
        config.files.iter().for_each(|path| self.note(path));
        let layers = config.layers.into_iter().filter_map(|mut layer| {
            drop_without_effect(&mut layer.table);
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
    fn environment(&self, name: &str) -> Value {
        let given = self.nextest.variable(name);
        let given = given.map(|value| Value::digest_of(value.as_encoded_bytes()));
        let Some((_, entry)) = self.settings.variable(name) else {
            return given.unwrap_or_else(unset);
        };
        let given = given.map(|digest| digest.to_string());
        digest_of(self.portable(json!([given, entry])))
    }

    /// The value that Cargo compares to decide whether a build script runs again. It does not see
    /// what it sets for the script alone, such as `TARGET`. The process wins over an entry of the
    /// `[env]` table without `force`.
    // @mara implements ADR-CONTEXT-INPUTS
    fn script_environment(&self, name: &str) -> Value {
        let given = self.nextest.variable(name);
        let entry = self.settings.variable(name);
        // Cargo reads this one in place of the entry, unless `--config` sets the entry.
        let key = name.replace(['-', '.'], "_").to_uppercase();
        let replacement = self.nextest.variable(&format!("CARGO_ENV_{key}"));
        let replacement = replacement.filter(|_| entry.is_some());
        let is_forced = replacement.is_none()
            && entry
                .as_ref()
                .is_some_and(|(_, entry)| entry.get(1).is_some_and(|force| **force == true));
        let given = given.filter(|_| !is_forced);
        if given.as_ref().is_some_and(|value| value.to_str().is_none()) {
            return Value::Text(NOT_UTF8.into());
        }
        let given = given.map(|value| text_of(&value));
        if let (Some(replacement), Some((_, entry))) = (replacement, &entry) {
            // Which one wins depends on where the entry comes from.
            let sources = json!([given, text_of(&replacement), entry]);
            return digest_of(json!(["sources", sources]));
        }
        let value = given.or_else(|| entry.map(|(value, _)| value.to_owned()));
        value.map_or_else(unset, |value| digest_of(self.placed(&value)))
    }

    /// The value with its place below the reported root, if it is a path there. No other value has
    /// the same form.
    fn placed(&self, value: &str) -> Json {
        let root = self.root.to_str();
        let below = root.and_then(|root| value.strip_prefix(root));
        match below.filter(|below| below.is_empty() || below.starts_with('/')) {
            Some(below) => json!(["below-root", below]),
            None => json!(["value", value]),
        }
    }

    /// The content of a declared program or file. This does not note the file, since a change of
    /// its executable bit alone leaves the digest equal.
    // @mara implements ADR-DECLARED-INPUTS
    fn runtime(&self, name: &str) -> Result<Value, ContextError> {
        if name.contains('/') {
            return file(&self.root.join(name));
        }
        let given = self.program_on(&self.nextest.variable("PATH").unwrap_or_default(), name)?;
        let Some((path, entry)) = self.settings.variable("PATH") else {
            return Ok(given);
        };
        // Cargo decides which of the two paths a test sees.
        let other = self.program_on(path.as_ref(), name)?;
        let values = [given, other].map(|value| value.to_string());
        Ok(digest_of(json!([values, entry.get(1)])))
    }

    /// The content of the program that the system would start from this search path. A test runs in
    /// the directory of its package, so a relative entry names another file for each package.
    fn program_on(&self, path: &OsStr, name: &str) -> Result<Value, ContextError> {
        for directory in std::env::split_paths(path) {
            if directory.is_relative() {
                let error = format!(
                    "`PATH` has the relative entry `{}`, so the program `{name}` depends on the \
                     directory of each test. Declare the program by its path in `runtime`, such \
                     as `tools/{name}`",
                    directory.display()
                );
                return Err(io::Error::other(error).into());
            }
            let candidate = directory.join(name);
            if is_program(&candidate) {
                return file(&candidate);
            }
        }
        Ok(missing())
    }

    fn text(&self, sources: Sources) -> Value {
        Value::Text(sorted_text(&self.portable(Json::Object(sources))))
    }

    fn text_or(&self, sources: Sources, empty: &str) -> Value {
        if sources.is_empty() {
            return Value::Text(empty.into());
        }
        self.text(sources)
    }

    fn digest(&self, value: Json) -> Value {
        digest_of(self.portable(value))
    }

    /// Whether the path leads into the reported root, by its text or through a link to the root.
    fn is_inside(&self, path: &Path) -> bool {
        let root = self.root.canonicalize();
        let leads_inside = |path: &Path| match (path.canonicalize(), &root) {
            (Ok(path), Ok(root)) => path.starts_with(root),
            _ => false,
        };
        // A program that does not exist yet still has a directory.
        path.starts_with(self.root) || path.ancestors().any(leads_inside)
    }

    /// Put a digest in place of each value that is not known to be without secrets.
    // @mara implements ADR-CONTEXT-INPUTS
    fn hide(&self, sources: &mut Sources, readable: impl Fn(&str) -> bool) {
        for (name, value) in sources {
            if !readable(name) {
                *value = self.digest(value.take()).to_string().into();
            }
        }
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
        // `/mnt/home/ws` and `/home/ws-2` do not hold `/home/ws`. `-L/home/ws/lib` and
        // `file:///home/ws` do.
        let is_delimiter = |c: char| c.is_whitespace() || "=:,;#\"'".contains(c);
        let word = result.rsplit(is_delimiter).next().unwrap_or_default();
        let whole = (!word.contains('/') || result.ends_with("://"))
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
pub(crate) fn relative(root: &Path, path: &Path) -> PathBuf {
    let shared = root.components().zip(path.components());
    let shared = shared.take_while(|(one, other)| one == other).count();
    let up = root.components().skip(shared).map(|_| Component::ParentDir);
    up.chain(path.components().skip(shared)).collect()
}

/// The names below `root` of a file: the one given and, for a symbolic link, the one it leads to.
/// `root` is canonical.
fn below(root: &Path, path: &Path) -> BTreeSet<SourcePath> {
    let given = match (path.parent(), path.file_name()) {
        (Some(directory), Some(name)) => real(directory).join(name),
        _ => real(path),
    };
    let names = [given, real(path)];
    let names = names.iter().filter_map(|path| path.strip_prefix(root).ok());
    names.filter_map(SourcePath::new).collect()
}

/// The settings of nextest's JUnit report that change neither which tests exist or are eligible, nor
/// what they execute, nor their result in the report. Each place has the keys that nextest reads
/// there. `flaky-fail-status` is not among them, because it can report a failed test as passed.
const PROFILE_JUNIT: [&str; 5] = [
    "path",
    "report-name",
    "store-success-output",
    "store-failure-output",
    "report-skipped",
];
const OVERRIDE_JUNIT: [&str; 3] = [
    "store-success-output",
    "store-failure-output",
    "report-skipped",
];
const SETUP_SCRIPT_JUNIT: [&str; 2] = ["store-success-output", "store-failure-output"];

/// Drop what only decides when and how often a test runs or what the JUnit report holds, and every
/// table that this leaves empty. Keep the order of the setup scripts.
fn drop_without_effect(config: &mut toml::Table) {
    let empty = |value: &toml::Value| value.as_table().is_some_and(toml::Table::is_empty);
    if let Some(toml::Value::Table(groups)) = config.get_mut("test-groups") {
        for (_, group) in groups.iter_mut() {
            if let Some(group) = group.as_table_mut() {
                group.remove("max-threads");
            }
        }
        groups.retain(|_, group| !empty(group));
    }
    let setup = config.get_mut("scripts").and_then(|it| it.get_mut("setup"));
    normalize_setup_scripts(setup);
    // Nextest still accepts the old name of the table.
    normalize_setup_scripts(config.get_mut("script"));
    if let Some(toml::Value::Table(profiles)) = config.get_mut("profile") {
        for (_, profile) in profiles.iter_mut() {
            let Some(profile) = profile.as_table_mut() else {
                continue;
            };
            drop_retries_and_threads(profile);
            drop_junit(profile, &PROFILE_JUNIT);
            if let Some(toml::Value::Array(overrides)) = profile.get_mut("overrides") {
                overrides.retain_mut(|item| {
                    let Some(item) = item.as_table_mut() else {
                        return true;
                    };
                    drop_retries_and_threads(item);
                    drop_junit(item, &OVERRIDE_JUNIT);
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

/// Drop the JUnit settings of the setup scripts, and list the scripts as `[name, script]` in the
/// order of the file. Nextest starts them in that order, and a digest sorts the keys of a table.
// @mara implements ADR-CONTEXT-INPUTS
fn normalize_setup_scripts(scripts: Option<&mut toml::Value>) {
    let Some(scripts) = scripts else { return };
    let table = match scripts {
        toml::Value::Table(table) if !table.is_empty() => table,
        _ => return,
    };
    let listed = std::mem::take(table).into_iter().map(|(name, mut script)| {
        if let Some(script) = script.as_table_mut() {
            drop_junit(script, &SETUP_SCRIPT_JUNIT);
        }
        toml::Value::Array(vec![name.into(), script])
    });
    *scripts = toml::Value::Array(listed.collect());
}

fn drop_junit(table: &mut toml::Table, names: &[&str]) {
    if let Some(toml::Value::Table(report)) = table.get_mut("junit") {
        report.retain(|name, _| !names.contains(&name));
        if report.is_empty() {
            table.remove("junit");
        }
    }
}

/// The packages that Cargo takes from the directories of a `paths` setting. It searches them, and
/// skips hidden ones, build output, and manifests that it cannot read.
fn packages_below(mut pending: Vec<PathBuf>) -> Vec<PathBuf> {
    let (mut packages, mut visited) = (Vec::new(), BTreeSet::new());
    while let Some(directory) = pending.pop() {
        // A symbolic link can lead back here.
        if !fs::canonicalize(&directory).is_ok_and(|real| visited.insert(real)) {
            continue;
        }
        let manifest = directory.join("Cargo.toml");
        // Cargo still accepts the old name of the table.
        let names = ["package", "project"];
        let is_package = read_table(&manifest)
            .is_ok_and(|table| names.iter().any(|name| table.contains_key(*name)));
        for entry in fs::read_dir(&directory).into_iter().flatten().flatten() {
            let name = entry.file_name();
            let hidden = name.as_encoded_bytes().starts_with(b".");
            if !hidden && !(name == "target" && manifest.exists()) && entry.path().is_dir() {
                pending.push(entry.path());
            }
        }
        if is_package {
            packages.push(directory);
        }
    }
    packages
}

/// Whether the system would let this user start the file.
fn is_program(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|metadata| metadata.is_file())
        && accessat(CWD, path, Access::EXEC_OK, AtFlags::EACCESS).is_ok()
}

fn unset() -> Value {
    Value::Text("unset".into())
}

/// The value of a variable that Cargo cannot compare. No baseline holds it.
pub(super) const NOT_UTF8: &str = "not UTF-8";

fn missing() -> Value {
    Value::Text("missing".into())
}

fn file(path: &Path) -> Result<Value, ContextError> {
    match open_file(path).and_then(Value::digest_from) {
        Ok(digest) => Ok(digest),
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            Ok(missing())
        }
        Err(error) => Err(io_error(path)(error)),
    }
}

/// The keys of every table are sorted, so comments, order, layout and line endings of a file do not
/// count.
fn digest_of(value: impl Serialize) -> Value {
    Value::digest_of(sorted_text(&json!(value)))
}

/// The JSON text of a value with the keys of every table sorted. `serde_json` stops sorting them
/// when any crate of the build turns on its feature `preserve_order`.
fn sorted_text(value: &Json) -> String {
    serde_json::to_string(&Sorted(value)).expect("a JSON value has a text")
}

/// Serializes a value with the keys of every table sorted, and every array in its own order.
struct Sorted<'a>(&'a Json);

impl Serialize for Sorted<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.0 {
            Json::Object(fields) => sorted(fields).serialize(serializer),
            Json::Array(values) => serializer.collect_seq(values.iter().map(Sorted)),
            other => other.serialize(serializer),
        }
    }
}

fn sorted<'a>(
    fields: impl IntoIterator<Item = (&'a String, &'a Json)>,
) -> BTreeMap<&'a String, Sorted<'a>> {
    let fields = fields.into_iter();
    fields.map(|(name, value)| (name, Sorted(value))).collect()
}

/// Text that differs for any two values, even if they are not UTF-8.
pub(super) fn text_of(value: &OsStr) -> String {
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

    use serde_json::json;

    use super::{relative, replace_root, sorted, sorted_text};

    /// Without the feature `preserve_order` of `serde_json`, no JSON table can hold its keys out of
    /// order. So this gives them to `sorted` as a list. Every table goes through `sorted`, whose
    /// result does not depend on the feature.
    #[test]
    fn a_digest_sorts_the_keys_of_tables_and_keeps_the_order_of_arrays() {
        let fields = [
            ("version".to_owned(), json!([2, 1])),
            ("name".to_owned(), json!([{ "b": "\n", "a": null }, {}])),
        ];
        let text = r#"{"name":[{"a":null,"b":"\n"},{}],"version":[2,1]}"#;
        let given = fields.iter().map(|(name, value)| (name, value));
        assert_eq!(serde_json::to_string(&sorted(given)).unwrap(), text);
        let table = json!({ "version": fields[0].1, "name": fields[1].1 });
        assert_eq!(sorted_text(&table), text);
    }

    #[test]
    fn only_paths_below_the_root_lose_it() {
        let cases = [
            ("/home/ws", "<root>"),
            ("-L/home/ws/lib --cfg a", "-L<root>/lib --cfg a"),
            ("native=/home/ws:/home/ws/b", "native=<root>:<root>/b"),
            ("path+file:///home/ws#a@1", "path+file://<root>#a@1"),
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
