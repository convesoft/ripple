//! One requested suite: how to call nextest for it, and what its options and Cargo's configuration
//! say. Every part of Ripple reads a request here, so two parts cannot disagree about it.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::io::{self, ErrorKind};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde::de::DeserializeOwned;

/// How to call nextest for one requested suite.
#[derive(Clone, Debug)]
pub struct Nextest {
    pub working_directory: PathBuf,
    /// Changes to the inherited environment. `None` removes a variable.
    pub environment: BTreeMap<OsString, Option<OsString>>,
    /// Options for every call. They choose packages, targets, features, the Cargo profile, the
    /// nextest profile, and configuration files. Include the deprecated `--platform-filter`
    /// here because it removes whole binaries. Keep case filters in `filter_args`.
    pub common_args: Vec<OsString>,
    /// Filtersets, test names, partitions, `--run-ignored`, `--ignore-default-filter`,
    /// and the test binary arguments starting with `--`.
    pub filter_args: Vec<OsString>,
}

/// The short options of `cargo nextest list` and `run`, and whether a value follows.
const SHORT_OPTIONS: [(u8, &str, bool); 10] = [
    (b'E', "--filterset", true),
    (b'F', "--features", true),
    (b'P', "--profile", true),
    (b'R', "--rerun", true),
    (b'T', "--message-format", true),
    (b'h', "--help", false),
    (b'j', "--test-threads", true),
    (b'p', "--package", true),
    (b'r', "--release", false),
    (b'v', "--verbose", false),
];

/// The nextest profile of a request and the files that can define it.
#[derive(Debug)]
pub(crate) struct NextestConfig {
    pub profile: OsString,
    /// Highest priority first.
    pub layers: Vec<ConfigLayer>,
}

#[derive(Debug)]
pub(crate) struct ConfigLayer {
    /// The tool that supplied the file. `None` for the user's own file.
    pub tool: Option<String>,
    pub table: toml::Table,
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

    /// Whether `common_args` holds an option that takes no value. Give the long name.
    pub(crate) fn has_flag(&self, name: &str) -> bool {
        self.options().iter().any(|(option, _)| option == name)
    }

    /// The values of an option in `common_args`, in order. Give the long name.
    pub(crate) fn option_values(&self, name: &str) -> Vec<OsString> {
        let options = self.options().into_iter();
        options
            .filter(|(option, _)| option == name)
            .filter_map(|(_, value)| value)
            .collect()
    }

    /// Each option in `common_args` under its long name, with its value in the same argument or
    /// the next one. The value of an option that takes none is meaningless.
    fn options(&self) -> Vec<(OsString, Option<OsString>)> {
        let mut options = Vec::new();
        let mut args = self.common_args.iter().peekable();
        while let Some(arg) = args.next() {
            let bytes = arg.as_bytes();
            // As in nextest, a separate value cannot look like an option.
            let mut next = || {
                args.next_if(|next| !next.as_bytes().starts_with(b"-"))
                    .cloned()
            };
            if bytes.starts_with(b"--") {
                let (name, value) = match bytes.iter().position(|byte| *byte == b'=') {
                    Some(end) => (&bytes[..end], Some(os_string(&bytes[end + 1..]))),
                    None => (bytes, next()),
                };
                options.push((os_string(name), value));
                continue;
            }
            // Options without a value can share one argument with a last one that takes a value.
            let mut cluster = bytes.strip_prefix(b"-").unwrap_or_default();
            while let Some((letter, rest)) = cluster.split_first() {
                let known = SHORT_OPTIONS.iter().find(|(short, ..)| short == letter);
                let Some((_, name, takes_value)) = known else {
                    // Nextest rejects the whole argument.
                    break;
                };
                if !takes_value {
                    options.push((name.into(), None));
                    cluster = rest;
                    continue;
                }
                let value = match rest {
                    [] => next(),
                    _ => Some(os_string(rest.strip_prefix(b"=").unwrap_or(rest))),
                };
                options.push((name.into(), value));
                break;
            }
        }
        options
    }

    /// Cargo's own merged configuration, without the environment. An unreadable one is an error.
    pub(crate) fn cargo_config<T: DeserializeOwned>(&self) -> io::Result<T> {
        let output = self.config_get(&["--format=json"])?;
        serde_json::from_slice(&output)
            .map_err(|error| io::Error::other(format!("cannot read cargo config get: {error}")))
    }

    /// The directory that a relative path in this Cargo setting starts from.
    pub(crate) fn config_base(&self, setting: &str) -> io::Result<PathBuf> {
        // Asking for one setting would mix in the environment, which `cargo_config` leaves out.
        let output = self.config_get(&["--show-origin"])?;
        let output = String::from_utf8_lossy(&output);
        let start = format!("{setting} = ");
        let mut lines = output.lines().skip_while(|line| !line.starts_with(&start));
        // Each part of an array has a line of its own, and can come from another file.
        let first = lines.next().into_iter();
        let lines = first.chain(lines.take_while(|line| line.starts_with(' ')));
        let mut bases: Vec<_> = lines
            .filter(|line| !line.ends_with(" = ["))
            .map(|line| origin_base(line, &self.working_directory))
            .collect();
        bases.dedup();
        match bases.as_slice() {
            [Some(base)] => Ok(base.clone()),
            _ => Err(io::Error::other(format!(
                "cannot tell which directory the relative path in Cargo's `{setting}` starts \
                 from. Write an absolute path"
            ))),
        }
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
            command.arg("--config").arg(setting);
        }
        Ok(run("cargo config get", command)?.stdout)
    }

    /// The profile and the configuration files that nextest would use in this workspace.
    pub(crate) fn nextest_config(&self, workspace: &Path) -> io::Result<NextestConfig> {
        // Nextest accepts each option once, and rejects an empty profile name.
        let first = |name| self.option_values(name).into_iter().next();
        let profile = first("--profile")
            .or_else(|| self.variable("NEXTEST_PROFILE"))
            .unwrap_or_else(|| "default".into());

        let mut layers = Vec::new();
        let explicit = first("--config-file").map(|path| self.working_directory.join(path));
        let optional = explicit.is_none();
        let path = explicit.unwrap_or_else(|| workspace.join(".config/nextest.toml"));
        match read_table(&path) {
            Ok(table) => layers.push(ConfigLayer { tool: None, table }),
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
            layers.push(ConfigLayer {
                tool: Some(tool.into()),
                table: read_table(&self.working_directory.join(path))?,
            });
        }
        Ok(NextestConfig { profile, layers })
    }
}

/// The directory that a relative path starts from, given a line of `cargo config get
/// --show-origin`. `None` if the line does not tell.
pub(crate) fn origin_base(line: &str, working_directory: &Path) -> Option<PathBuf> {
    let (_, origin) = line.rsplit_once(" # ")?;
    if origin == "--config cli option" {
        return Some(working_directory.into());
    }
    // A path in `<base>/.cargo/config.toml` is relative to `<base>`.
    let origin = Path::new(origin);
    let base = origin.is_absolute().then(|| origin.parent()?.parent());
    base.flatten().map(Path::to_owned)
}

/// Run a tool and return its output. The error names the tool and holds what it said.
pub(crate) fn run(name: &str, mut command: Command) -> io::Result<Output> {
    let output = command
        .output()
        .map_err(|error| io::Error::new(error.kind(), format!("cannot start {name}: {error}")))?;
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

/// Read a TOML file. The error names it.
pub(crate) fn read_table(path: &Path) -> io::Result<toml::Table> {
    let text = std::fs::read_to_string(path).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("cannot read {}: {error}", path.display()),
        )
    })?;
    toml::from_str(&text)
        .map_err(|error| io::Error::other(format!("cannot parse {}: {error}", path.display())))
}

fn os_string(bytes: &[u8]) -> OsString {
    OsStr::from_bytes(bytes).to_owned()
}
