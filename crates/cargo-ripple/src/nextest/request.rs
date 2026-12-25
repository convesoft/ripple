//! One requested suite: how to call nextest for it, and what its options and Cargo's configuration
//! say. Every part of Ripple reads a request here, so two parts cannot disagree about it.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, ErrorKind, Write as _};
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde::de::DeserializeOwned;
use toml_edit::{Array, DocumentMut, InlineTable, Item, Table};

use super::options::{Options, Other, Parts, joined};
use crate::process;

/// How to call nextest for one requested suite.
#[derive(Clone, Debug)]
pub struct Nextest {
    pub working_directory: PathBuf,
    /// Changes to the inherited environment. `None` removes a variable.
    pub environment: BTreeMap<OsString, Option<OsString>>,
    /// Options for every call. They choose packages, targets, features, the Cargo profile, the
    /// nextest profile, and configuration files.
    pub common_args: Vec<OsString>,
    /// Filtersets, test names, partitions, `--run-ignored`, `--ignore-default-filter`,
    /// `--platform-filter`, and the test binary arguments starting with `--`.
    pub filter_args: Vec<OsString>,
}

/// The nextest profile of a request and the files that can define it, as they were at one time.
#[derive(Debug)]
pub struct NextestConfig {
    pub(crate) profile: OsString,
    /// Highest priority first.
    pub(crate) layers: Vec<ConfigLayer>,
    /// Every file that was read, or would be if it existed.
    pub(crate) files: Vec<PathBuf>,
}

#[derive(Debug)]
pub(crate) struct ConfigLayer {
    /// The tool that supplied the file. `None` for the user's own file.
    pub tool: Option<String>,
    pub text: String,
    pub table: toml::Table,
}

impl ConfigLayer {
    fn read(tool: Option<String>, path: &Path) -> io::Result<Self> {
        let text = read_text(path)?;
        let table = parse_table(&text, path)?;
        Ok(Self { tool, text, table })
    }
}

impl Nextest {
    /// Cargo in the requested directory and environment. `environment` can name another Cargo.
    pub(crate) fn cargo(&self) -> Command {
        let cargo = self.environment.get(OsStr::new("CARGO")).cloned().flatten();
        self.program(&cargo.unwrap_or_else(|| "cargo".into()))
    }

    /// Any program in the requested directory and environment.
    pub(crate) fn program(&self, program: &OsStr) -> Command {
        let mut command = Command::new(program);
        command.current_dir(&self.working_directory);
        for (name, value) in &self.environment {
            match value {
                Some(value) => command.env(name, value),
                None => command.env_remove(name),
            };
        }
        command
    }

    /// The value nextest sees for this variable.
    pub(crate) fn variable(&self, name: &str) -> Option<OsString> {
        match self.environment.get(OsStr::new(name)) {
            Some(value) => value.clone(),
            None => std::env::var_os(name),
        }
    }

    /// Every variable nextest sees.
    pub(crate) fn variables(&self) -> BTreeMap<OsString, OsString> {
        let mut variables: BTreeMap<_, _> = std::env::vars_os().collect();
        for (name, value) in &self.environment {
            match value {
                Some(value) => variables.insert(name.clone(), value.clone()),
                None => variables.remove(name),
            };
        }
        variables
    }

    /// Reject options that nextest would reject for a missing or repeated value. Two readers of
    /// such a request could take it for two different suites.
    pub fn check(&self) -> io::Result<()> {
        let options = Options::parse(&self.common_args);
        options.check().map_err(io::Error::other)
    }

    /// The manifest that the request names. Everything that needs it asks here.
    pub(crate) fn manifest_path(&self) -> io::Result<Option<OsString>> {
        self.check()?;
        Ok(self.option_values("--manifest-path").pop())
    }

    /// Whether `common_args` holds an option. Give the long name.
    pub(crate) fn has_flag(&self, name: &str) -> bool {
        Options::parse(&self.common_args).has(name)
    }

    /// The values of an option in `common_args`, in order. Give the long name.
    pub(crate) fn option_values(&self, name: &str) -> Vec<OsString> {
        Options::parse(&self.common_args).values(name)
    }

    /// Every option in `common_args` that Ripple does not know, in order.
    pub(crate) fn other_options(&self) -> Vec<Other> {
        Options::parse(&self.common_args).other
    }

    /// The options sorted by the command that takes them. An option that Ripple does not know is an
    /// error, since the build would leave it out in silence.
    pub(crate) fn parts(&self) -> io::Result<Parts> {
        self.check()?;
        self.require_own_build()?;
        let parts = Options::parse(&self.common_args).parts();
        let mut parts = parts.map_err(|option| {
            io::Error::other(format!(
                "Ripple does not support the option `{}`",
                option.display()
            ))
        })?;
        parts.filters.extend(self.filter_args.iter().cloned());
        Ok(parts)
    }

    /// The same request with its options sorted for a listing. Only `filter_args` then decide
    /// which of the built tests are eligible, so a rule's filterset is not joined with the
    /// caller's.
    pub(crate) fn for_listing(&self) -> io::Result<Self> {
        let parts = self.parts()?;
        let mut common_args = parts.global;
        if let Some(path) = self.manifest_path()? {
            common_args.push(joined("--manifest-path", Some(path)));
        }
        common_args.extend(parts.suite);
        // Only a collection builds in a directory of its own.
        if let Some(directory) = self.option_values("--target-dir").pop() {
            common_args.push(joined("--target-dir", Some(directory)));
        }
        Ok(Self {
            common_args,
            filter_args: parts.filters,
            ..self.clone()
        })
    }

    /// Reject a request for tests that an earlier build made. Nothing here describes that build.
    pub(crate) fn require_own_build(&self) -> io::Result<()> {
        match Options::parse(&self.common_args).reused_build() {
            None => Ok(()),
            Some(option) => Err(io::Error::other(format!(
                "`{option}` runs tests from an earlier build, which Ripple does not support. \
                 Remove it to build the tests here"
            ))),
        }
    }

    /// Cargo's own merged configuration, without the environment. An unreadable one is an error.
    pub(crate) fn cargo_config<T: DeserializeOwned>(&self) -> io::Result<T> {
        let output = self.config_get(&["--format=json"])?;
        serde_json::from_slice(&output)
            .map_err(|error| io::Error::other(format!("cannot read cargo config get: {error}")))
    }

    /// The same configuration as lines that also name the file of each value.
    pub(crate) fn cargo_origins(&self) -> io::Result<String> {
        let output = self.config_get(&["--show-origin"])?;
        Ok(String::from_utf8_lossy(&output).into_owned())
    }

    /// Only Cargo can apply its includes and merging. `cargo config` is unstable, so enable it for
    /// this process alone.
    fn config_get(&self, args: &[&str]) -> io::Result<Vec<u8>> {
        let mut command = self.cargo();
        command
            .args(["-Zunstable-options", "config", "get"])
            .args(args)
            .env("RUSTC_BOOTSTRAP", "1");
        for setting in self.option_values("--config") {
            command.arg(joined("--config", Some(setting)));
        }
        Ok(run("cargo config get", command)?.stdout)
    }

    /// The profile and the configuration files that nextest would use in this workspace.
    pub(crate) fn nextest_config(&self, workspace: &Path) -> io::Result<NextestConfig> {
        // Nextest accepts each option once, and rejects an empty profile name.
        let first = |name| self.option_values(name).into_iter().next();
        let profile = first("--profile")
            .or_else(|| self.variable("NEXTEST_PROFILE"))
            .unwrap_or_else(|| match self.variable("MIRI_SYSROOT") {
                Some(_) => "default-miri".into(),
                None => "default".into(),
            });

        let mut layers = Vec::new();
        let explicit = first("--config-file").map(|path| self.working_directory.join(path));
        let optional = explicit.is_none();
        let path = explicit.unwrap_or_else(|| workspace.join(".config/nextest.toml"));
        let mut files = vec![path.clone()];
        match ConfigLayer::read(None, &path) {
            Ok(layer) => layers.push(layer),
            Err(error)
                if optional
                    && matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {}
            Err(error) => return Err(error),
        }
        for value in self.option_values("--tool-config-file") {
            let value = value.to_string_lossy();
            let (tool, path) = value.split_once(':').ok_or_else(|| {
                io::Error::other(format!("`--tool-config-file {value}` names no tool"))
            })?;
            files.push(path.into());
            layers.push(ConfigLayer::read(Some(tool.into()), path.as_ref())?);
        }
        Ok(NextestConfig {
            profile,
            layers,
            files,
        })
    }

    /// The same request with `filterset` as the default filter of the profile in `config`. `file`
    /// receives a copy of the user's configuration that says so.
    ///
    /// Nextest takes the first default filter that an override gives for the platform, before the
    /// plain one of a profile. It reads the active profile before the inherited ones, and the
    /// user's file before those of tools. So the first override in this place always applies, as
    /// long as nextest uses this profile. The request therefore names it.
    // @mara implements ADR-TWO-INVENTORIES
    pub(crate) fn with_default_filter(
        &self,
        config: &NextestConfig,
        filterset: &str,
        file: &Path,
    ) -> io::Result<Self> {
        let user = config.layers.iter().find(|layer| layer.tool.is_none());
        let text = user.map_or("", |layer| &layer.text);
        let profile = config.profile.to_string_lossy();
        let text = with_first_override(text, &profile, filterset).ok_or_else(|| {
            io::Error::other(format!("the nextest profile `{profile}` is not valid"))
        })?;
        // The user's file can be private.
        let mut options = File::options();
        let mut copy = options
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(file)?;
        copy.write_all(text.as_bytes())?;

        // Sorted options hold each value in the argument of its name.
        let mut request = self.for_listing()?;
        let args = &mut request.common_args;
        args.retain(|arg| {
            let arg = arg.as_bytes();
            !arg.starts_with(b"--config-file=") && !arg.starts_with(b"--profile=")
        });
        args.extend(["--config-file".into(), file.into()]);
        args.push(joined("--profile", Some(&config.profile)));
        args.extend(self.parts()?.run);
        Ok(request)
    }
}

/// Put a default filter for every platform before the other overrides of a profile. Everything else
/// keeps its place, since nextest runs setup scripts in the order of the file. `None` if something
/// that has to be a table or an array is not.
fn with_first_override(text: &str, profile: &str, filterset: &str) -> Option<String> {
    let mut document: DocumentMut = text.parse().ok()?;
    let mut entry = InlineTable::new();
    entry.insert("platform", "cfg(all())".into());
    entry.insert("default-filter", filterset.into());

    // A new value is valid in every form that the table around it can have.
    let empty = || toml_edit::value(InlineTable::new());
    let profiles = document.entry("profile").or_insert_with(empty);
    let profiles = profiles.as_table_like_mut()?;
    let settings = profiles.entry(profile).or_insert_with(empty);
    let settings = settings.as_table_like_mut()?;
    let overrides = settings.entry("overrides");
    match overrides.or_insert_with(|| toml_edit::value(Array::new())) {
        Item::ArrayOfTables(tables) => {
            let mut first = entry.into_table();
            // Tables with one position keep the order of the array.
            first.set_position(tables.get(0).and_then(Table::position));
            let rest = std::mem::take(tables);
            *tables = std::iter::once(first).chain(rest).collect();
        }
        overrides => overrides.as_array_mut()?.insert(0, entry),
    }
    Some(document.to_string())
}

/// The directory that a relative path starts from, given a line of `cargo config get
/// --show-origin`. `None` if the line does not tell.
pub(crate) fn origin_base(line: &str, working_directory: &Path) -> Option<PathBuf> {
    let (_, origin) = line.rsplit_once(" # ")?;
    if origin == "--config cli option" {
        return Some(working_directory.into());
    }
    // A path in `<base>/.cargo/config.toml` is relative to `<base>`.
    let base = origin_file(line)?.parent()?.parent();
    base.map(Path::to_owned)
}

/// The configuration file that such a line names. `None` for a value from the command line.
pub(crate) fn origin_file(line: &str) -> Option<&Path> {
    let (_, origin) = line.rsplit_once(" # ")?;
    let origin = Path::new(origin);
    origin.is_absolute().then_some(origin)
}

/// Run a tool and return its output. The error names the tool and holds its [`message`].
pub(crate) fn run(name: &str, mut command: Command) -> io::Result<Output> {
    let output = process::output(&mut command)
        .map_err(|error| io::Error::new(error.kind(), format!("cannot start {name}: {error}")))?;
    if output.status.success() {
        return Ok(output);
    }
    // Formatting the command would also print the user's environment.
    Err(io::Error::other(format!(
        "{name} failed ({}): {}",
        output.status,
        message(&command, &output)
    )))
}

/// What a failed tool said. Cargo repeats a `--config` argument that it rejects, which can hold
/// credentials, so an error about a command with one tells how to see the message instead.
// @mara implements ADR-CONTEXT-INPUTS
pub(crate) fn message(command: &Command, output: &Output) -> String {
    let mut args = command.get_args().map(OsStr::as_encoded_bytes);
    if args.any(|arg| arg == b"--config" || arg.starts_with(b"--config=")) {
        return "its message can repeat the value of a `--config` option, so it is not shown. Run \
                the same command with your `--config` options to see it"
            .into();
    }
    String::from_utf8_lossy(&output.stderr).trim().to_owned()
}

/// Open a regular file. Opening a pipe would wait for a writer, so this never waits, and it
/// checks the file that it opened, which can differ from the one that had the name before.
pub(crate) fn open_file(path: &Path) -> io::Result<File> {
    let flags = rustix::fs::OFlags::NONBLOCK.bits().cast_signed();
    let file = File::options().read(true).custom_flags(flags).open(path)?;
    if !file.metadata()?.is_file() {
        let error = "it is not a regular file";
        return Err(io::Error::new(ErrorKind::InvalidInput, error));
    }
    Ok(file)
}

/// Read a TOML file. The error names it.
pub(crate) fn read_table(path: &Path) -> io::Result<toml::Table> {
    parse_table(&read_text(path)?, path)
}

fn read_text(path: &Path) -> io::Result<String> {
    let text = open_file(path).and_then(io::read_to_string);
    text.map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("cannot read {}: {error}", path.display()),
        )
    })
}

fn parse_table(text: &str, path: &Path) -> io::Result<toml::Table> {
    toml::from_str(text)
        .map_err(|error| io::Error::other(format!("cannot parse {}: {error}", path.display())))
}

#[cfg(test)]
mod tests {
    use super::{parse_table, with_first_override};

    // @mara verifies ADR-TWO-INVENTORIES
    #[test]
    fn the_override_comes_first_in_every_form_and_nothing_else_moves() {
        let user = r#"platform = "cfg(unix)", default-filter = "all()""#;
        let table = "platform = \"cfg(unix)\"\ndefault-filter = \"all()\"\n";
        // The number of overrides that the profile has already.
        for (text, others) in [
            (String::new(), 0),
            ("# note\n[store]\ndir = 'x' # kept\n".into(), 0),
            ("[profile.default]\nretries = 1\n".into(), 0),
            (
                "[profile.ci.junit]\npath = 'x'\n[scripts.setup.a]\ncommand = 'x'\n".into(),
                0,
            ),
            ("profile.ci.retries = 2\n[store]\ndir = 'x'\n".into(), 0),
            ("[profile]\nci = { retries = 2 }\n".into(), 0),
            (
                format!("profile = {{ ci = {{ overrides = [{{ {user} }}] }} }}\n"),
                1,
            ),
            (
                format!("[profile.ci]\noverrides = [\n  # note\n  {{ {user} }},\n]\n"),
                1,
            ),
            (
                // The array comes before its own profile, and an override has a table of its own.
                format!(
                    "[[profile.ci.overrides]]\n{table}[profile.ci.overrides.junit]\n\
                     store-success-output = true\n[scripts.setup.z]\ncommand = 'z'\n\
                     [[profile.ci.overrides]]\n{table}[scripts.setup.a]\ncommand = 'a'\n\
                     [profile.ci]\nretries = 2\n"
                ),
                2,
            ),
        ] {
            let copy = with_first_override(&text, "ci", "test(=a)").unwrap();
            let mut parsed = parse_table(&copy, "copy".as_ref()).unwrap();
            let overrides = parsed["profile"]["ci"]["overrides"].as_array_mut().unwrap();
            let first = overrides.remove(0);
            assert_eq!(first["platform"].as_str(), Some("cfg(all())"), "{copy}");
            assert_eq!(first["default-filter"].as_str(), Some("test(=a)"), "{copy}");
            assert_eq!(overrides.len(), others, "{copy}");
            if others > 0 {
                let original = parse_table(&text, "text".as_ref()).unwrap();
                assert_eq!(parsed, original, "{copy}");
            }
            // Every line is still there, in the same order.
            if !text.contains('{') {
                let mut lines = copy.lines();
                let kept = text.lines().all(|line| lines.any(|copied| copied == line));
                assert!(kept, "{text}\n---\n{copy}");
            }
        }
        assert_eq!(with_first_override("profile = 1", "ci", "all()"), None);
    }
}
