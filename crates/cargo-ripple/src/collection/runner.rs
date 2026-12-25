//! The private target runner that gives each test attempt its own LLVM profiles.
//!
//! Nextest starts it through a link in a private directory, next to its settings. Tests inherit
//! nothing from it except `LLVM_PROFILE_FILE`.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::io::{self, ErrorKind};
use std::os::unix::fs::symlink;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::str::FromStr;

use cargo_platform::{Cfg, Platform};
use serde::{Deserialize, Serialize};
use tempfile::TempDir;

use super::AttemptId;
use crate::build::BuildConfig;
use crate::nextest::{Platforms, TestId, TestSuite};

const LINK_NAME: &str = "ripple-target-runner";
const SETTINGS_NAME: &str = "settings.json";
const ATTEMPTS_NAME: &str = "attempts";
const RECORD_NAME: &str = "attempt.json";
/// Nextest sets this for a test and leaves it unset while it lists tests.
pub(super) const TEST_NAME: &str = "NEXTEST_TEST_NAME";

/// The user's values of the variables that the instrumented build replaces.
type Settings = BTreeMap<OsString, Option<OsString>>;

/// Who runs in one attempt directory.
#[derive(Deserialize, Serialize)]
struct Record {
    run_id: String,
    binary_id: String,
    test_name: String,
    attempt: u32,
    test_pid: u32,
}

/// The private files of one collection. They disappear with this value.
pub(super) struct Session {
    directory: TempDir,
    triples: BTreeSet<String>,
}

/// What the runner saw.
pub(super) struct Attempts {
    pub run_ids: BTreeSet<String>,
    pub profiles: BTreeMap<AttemptId, Profiles>,
}

/// The test and its descendants share a directory. Only the test inherits the runner's PID.
pub(super) struct Profiles {
    pub directory: PathBuf,
    pub test_pid: u32,
}

impl Session {
    pub fn create(config: &BuildConfig, platforms: &Platforms) -> io::Result<Self> {
        let directory = tempfile::Builder::new()
            .prefix("collect-")
            .tempdir_in(config.scratch_parent())?;
        let path = directory.path();
        if path.as_os_str().as_encoded_bytes().contains(&b'%') {
            // LLVM expands it and offers no escape.
            return Err(io::Error::other(format!(
                "coverage profiles cannot use a directory with % in its path: {}",
                path.display()
            )));
        }
        std::fs::create_dir(path.join(ATTEMPTS_NAME))?;
        let settings = serde_json::to_vec(&Vec::from_iter(config.replaced_variables()))?;
        std::fs::write(path.join(SETTINGS_NAME), settings)?;
        symlink(config.ripple(), path.join(LINK_NAME))?;
        Ok(Self {
            triples: triples(platforms),
            directory,
        })
    }

    pub fn directory(&self) -> &Path {
        self.directory.path()
    }

    pub fn nextest_args(&self) -> impl Iterator<Item = String> {
        let link = self.directory.path().join(LINK_NAME);
        // JSON escapes are also valid in a TOML basic string. The array keeps spaces intact.
        let link = serde_json::Value::from(link.to_string_lossy());
        self.triples.iter().flat_map(move |triple| {
            let setting = format!("target.\"{triple}\".runner=[{link}]");
            ["--config".to_owned(), setting]
        })
    }

    pub fn attempts(&self, suite: &TestSuite) -> io::Result<Attempts> {
        let mut attempts = Attempts {
            run_ids: BTreeSet::new(),
            profiles: BTreeMap::new(),
        };
        for entry in std::fs::read_dir(self.directory.path().join(ATTEMPTS_NAME))? {
            let directory = entry?.path();
            let content = match std::fs::read(directory.join(RECORD_NAME)) {
                Ok(content) => content,
                // The runner failed here and ran the test without coverage.
                Err(error) if error.kind() == ErrorKind::NotFound => continue,
                Err(error) => return Err(error),
            };
            let record: Record = serde_json::from_slice(&content)?;
            let attempt = AttemptId {
                test: TestId {
                    binary: suite.binary_id(&record.binary_id),
                    name: record.test_name,
                },
                number: record.attempt,
            };
            attempts.run_ids.insert(record.run_id);
            let message = format!(
                "two processes ran attempt {} of {}",
                attempt.number, attempt.test
            );
            let profiles = Profiles {
                directory,
                test_pid: record.test_pid,
            };
            if attempts.profiles.insert(attempt, profiles).is_some() {
                return Err(io::Error::other(message));
            }
        }
        Ok(attempts)
    }
}

fn triples(platforms: &Platforms) -> BTreeSet<String> {
    std::iter::once(&platforms.host)
        .chain(&platforms.targets)
        .map(|platform| platform.platform.triple.clone())
        .collect()
}

/// The setting that already configures a runner for a platform under test.
///
/// Nextest would prefer Ripple's runner and drop the user's without notice. The caller must stop.
/// The result leaves out the runner's command, which can hold credentials.
// @mara implements ADR-RUN-EVIDENCE
pub(super) fn configured(suite: &TestSuite) -> io::Result<Option<String>> {
    #[derive(Deserialize)]
    struct Config {
        #[serde(default)]
        target: BTreeMap<String, serde_json::Value>,
    }

    let nextest = suite.nextest();
    let triples = triples(suite.platforms());
    for triple in &triples {
        let name = format!(
            "CARGO_TARGET_{}_RUNNER",
            triple.to_ascii_uppercase().replace('-', "_")
        );
        if nextest.variable(&name).is_some() {
            return Ok(Some(name));
        }
    }

    // Only Cargo can apply its includes and merging. The subcommand is unstable.
    let mut command = nextest.cargo();
    command
        .args(["-Zunstable-options", "config", "get", "--format=json"])
        .env("RUSTC_BOOTSTRAP", "1");
    for value in nextest.option_values("--config", None) {
        command.arg("--config").arg(value);
    }
    let config: Config = serde_json::from_slice(&stdout("cargo config get", command)?)?;
    let runners: Vec<_> = config
        .target
        .iter()
        .filter(|(_, settings)| settings.get("runner").is_some())
        .map(|(table, _)| table)
        .collect();
    if runners.is_empty() {
        return Ok(None);
    }
    for triple in &triples {
        let conditions = conditions(suite, triple)?;
        for table in &runners {
            // An unreadable condition counts as a conflict.
            let applies = Platform::from_str(table)
                .map_or(true, |platform| platform.matches(triple, &conditions));
            if applies {
                return Ok(Some(format!("target.'{table}'.runner")));
            }
        }
    }
    Ok(None)
}

/// The `cfg` values of a platform.
fn conditions(suite: &TestSuite, triple: &str) -> io::Result<Vec<Cfg>> {
    let mut command = Command::new(toolchain_path(suite.platforms(), "bin/rustc", 4)?);
    command.args(["--print=cfg", "--target", triple]);
    String::from_utf8_lossy(&stdout("rustc --print=cfg", command)?)
        .lines()
        .map(|line| Cfg::from_str(line).map_err(io::Error::other))
        .collect()
}

/// A path in the toolchain that built the tests, `depth` levels above its library directory.
pub(super) fn toolchain_path(
    platforms: &Platforms,
    path: &str,
    depth: usize,
) -> io::Result<PathBuf> {
    platforms
        .host
        .libdir
        .path
        .as_deref()
        .and_then(|libdir| libdir.ancestors().nth(depth))
        .map(|directory| directory.join(path))
        .ok_or_else(|| io::Error::other("nextest could not locate the Rust toolchain"))
}

pub(super) fn stdout(name: &str, mut command: Command) -> io::Result<Vec<u8>> {
    let output = command.output()?;
    if output.status.success() {
        return Ok(output.stdout);
    }
    // Formatting the command would also print the user's environment.
    Err(io::Error::other(format!(
        "{name} failed ({}): {}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    )))
}

/// Replace this process with the test binary if nextest started it through the runner link.
/// Returns `None` for an ordinary invocation and an error if the test cannot start.
// @mara implements REQ-ATTRIBUTION
pub fn exec_if_invoked() -> Option<io::Error> {
    let mut args = std::env::args_os();
    let link = PathBuf::from(args.next()?);
    if link.file_name() != Some(OsStr::new(LINK_NAME)) {
        return None;
    }
    let args: Vec<OsString> = args.collect();
    Some(match test_command(link.parent()?, &args) {
        Ok(mut command) => command.exec(),
        Err(error) => error,
    })
}

fn test_command(session: &Path, args: &[OsString]) -> io::Result<Command> {
    let (program, args) = args
        .split_first()
        .ok_or_else(|| io::Error::other("the runner needs the path of a test binary"))?;
    let mut command = Command::new(program);
    command.args(args);
    let settings: Vec<(OsString, Option<OsString>)> =
        serde_json::from_slice(&std::fs::read(session.join(SETTINGS_NAME))?)?;
    for (name, value) in Settings::from_iter(settings) {
        match value {
            Some(value) => command.env(name, value),
            None => command.env_remove(name),
        };
    }
    let profile = if std::env::var_os(TEST_NAME).is_some() {
        attempt_directory(session).map_or_else(
            |error| {
                // Keep the test's outcome. Without a record, collection reports the attempt.
                eprintln!("cargo-ripple: this test runs without coverage: {error}");
                "/dev/null".into()
            },
            // A process can load several instrumented files, and a child can reuse a process ID.
            |directory| directory.join("%p-%m.profraw"),
        )
    } else {
        // A listing must not leave profiles in the source tree.
        PathBuf::from("/dev/null")
    };
    command.env("LLVM_PROFILE_FILE", profile);
    Ok(command)
}

/// Create a directory for this attempt alone. Names of tests never become file names.
fn attempt_directory(session: &Path) -> io::Result<PathBuf> {
    let variable = |name: &str| {
        std::env::var(name).map_err(|error| io::Error::other(format!("{name}: {error}")))
    };
    let record = Record {
        run_id: variable("NEXTEST_RUN_ID")?,
        binary_id: variable("NEXTEST_BINARY_ID")?,
        test_name: variable(TEST_NAME)?,
        test_pid: std::process::id(),
        attempt: variable("NEXTEST_ATTEMPT")?
            .parse()
            .map_err(io::Error::other)?,
    };
    let directory = tempfile::Builder::new()
        .prefix("")
        .tempdir_in(session.join(ATTEMPTS_NAME))?
        .keep();
    std::fs::write(directory.join(RECORD_NAME), serde_json::to_vec(&record)?)?;
    Ok(directory)
}
