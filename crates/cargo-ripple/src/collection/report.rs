//! Nextest's own account of a run, compared with the plan and the runner's records.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::io::{self, BufReader, ErrorKind};
use std::path::{Path, PathBuf};
use std::process::ExitStatus;

use quick_junit::{Report, TestCaseStatus};
use toml::{Table, Value};

use super::{AttemptId, CollectError};
use crate::nextest::{TestId, TestSuite};

/// Nextest's verdict on one test.
pub(super) struct TestResult {
    pub passed: bool,
    pub attempts: u32,
}

/// Where nextest writes the JUnit report of this run.
pub(super) struct Destination {
    path: PathBuf,
    /// Set unless the user's profile already writes a report.
    tool_config: Option<PathBuf>,
    /// The run whose report was there before.
    previous: Option<String>,
}

impl Destination {
    /// Use the active profile's report if it has one, so the user still gets it.
    // @mara implements ADR-RUN-EVIDENCE
    pub fn choose(suite: &TestSuite, workspace: &Path, scratch: &Path) -> io::Result<Self> {
        let nextest = suite.nextest();
        let profile = nextest
            .option_values("--profile", Some("-P"))
            .into_iter()
            .next()
            .or_else(|| nextest.variable("NEXTEST_PROFILE"))
            .unwrap_or_else(|| "default".into());
        let profile = profile.to_string_lossy();
        let layers = configuration(suite, workspace)?;
        if let Some(path) = configured_report(&layers, workspace, &profile) {
            return Ok(Self {
                previous: read_report(&path).ok().and_then(|report| run_id(&report)),
                path,
                tool_config: None,
            });
        }

        let path = scratch.join("junit.xml");
        let tool_config = scratch.join("nextest.toml");
        // JSON escapes are also valid in a TOML basic string.
        let [name, file] = [profile, path.to_string_lossy()].map(serde_json::Value::from);
        fs::write(
            &tool_config,
            format!("[profile.{name}.junit]\npath = {file}\n"),
        )?;
        Ok(Self {
            path,
            tool_config: Some(tool_config),
            previous: None,
        })
    }

    pub fn nextest_args(&self) -> impl Iterator<Item = String> {
        self.tool_config.iter().flat_map(|path| {
            let config = format!("ripple:{}", path.display());
            ["--tool-config-file".to_owned(), config]
        })
    }

    /// Read the report if this run wrote it. `run_ids` come from the runner's records.
    pub fn read(
        &self,
        status: ExitStatus,
        suite: &TestSuite,
        run_ids: &BTreeSet<String>,
    ) -> Result<BTreeMap<TestId, TestResult>, CollectError> {
        let invalid = |reason: String| CollectError::InvalidReport {
            status,
            path: self.path.clone(),
            reason,
        };
        let absent = || CollectError::NoReport {
            status,
            path: self.path.clone(),
        };
        let report = match read_report(&self.path) {
            Ok(report) => report,
            Err(error) if error.kind() == ErrorKind::NotFound => return Err(absent()),
            Err(error) => return Err(invalid(error.to_string())),
        };
        let run_id =
            run_id(&report).ok_or_else(|| invalid("the report names no run".to_owned()))?;
        if self.previous.as_ref() == Some(&run_id) {
            return Err(absent());
        }
        if run_ids.iter().any(|id| *id != run_id) {
            return Err(invalid("the report belongs to another run".to_owned()));
        }

        let mut results = BTreeMap::new();
        for tests in report.test_suites {
            // Nextest reports a setup script as a suite. A package name cannot contain `@`.
            if tests.name.as_str().starts_with("@setup-script:") {
                continue;
            }
            let binary = suite.binary_id(tests.name.as_str());
            for case in tests.test_cases {
                let (passed, retries) = match case.status {
                    TestCaseStatus::Success { flaky_runs } => (true, flaky_runs.len()),
                    TestCaseStatus::NonSuccess { reruns, .. } => (false, reruns.runs.len()),
                    // The test did not run.
                    TestCaseStatus::Skipped { .. } => continue,
                };
                let test = TestId {
                    binary: binary.clone(),
                    name: case.name.as_str().to_owned(),
                };
                let result = TestResult {
                    passed,
                    attempts: u32::try_from(retries + 1).unwrap_or(u32::MAX),
                };
                let message = format!("the report lists {test} twice");
                if results.insert(test, result).is_some() {
                    return Err(invalid(message));
                }
            }
        }
        Ok(results)
    }
}

fn read_report(path: &Path) -> io::Result<Report> {
    Report::deserialize(BufReader::new(fs::File::open(path)?)).map_err(io::Error::other)
}

fn run_id(report: &Report) -> Option<String> {
    report.uuid.map(|uuid| uuid.to_string())
}

/// The user's nextest configuration files, highest priority first.
fn configuration(suite: &TestSuite, workspace: &Path) -> io::Result<Vec<Table>> {
    let nextest = suite.nextest();
    let explicit = nextest
        .option_values("--config-file", None)
        .into_iter()
        .next();
    let repository = match &explicit {
        Some(path) => nextest.working_directory.join(path),
        None => workspace.join(".config/nextest.toml"),
    };
    let tools = nextest.option_values("--tool-config-file", None);
    let tools = tools.iter().filter_map(|tool| {
        let (_, path) = tool.to_str()?.split_once(':')?;
        Some(PathBuf::from(path))
    });
    let mut layers = Vec::new();
    for path in std::iter::once(repository).chain(tools) {
        match fs::read_to_string(&path) {
            Ok(text) => layers.push(toml::from_str(&text).map_err(io::Error::other)?),
            // Nextest already rejected a missing explicit file during discovery.
            Err(error)
                if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(layers)
}

/// Resolve `junit.path` as nextest does. A wrong answer leaves the expected report absent.
fn configured_report(layers: &[Table], workspace: &Path, profile: &str) -> Option<PathBuf> {
    let setting = |keys: &[&str]| {
        layers.iter().find_map(|layer| {
            let (first, rest) = keys.split_first()?;
            rest.iter()
                .try_fold(layer.get(*first)?, |value, key| value.get(*key))
                .and_then(Value::as_str)
        })
    };
    let mut seen = BTreeSet::new();
    let mut current = profile;
    let path = loop {
        if let Some(path) = setting(&["profile", current, "junit", "path"]) {
            break path;
        }
        if current == "default" {
            return None;
        }
        seen.insert(current);
        current = setting(&["profile", current, "inherits"])
            .filter(|parent| !seen.contains(parent))
            .unwrap_or("default");
    };
    let store = setting(&["store", "dir"]).unwrap_or("target/nextest");
    Some(workspace.join(store).join(profile).join(path))
}

/// A run whose results differ from its plan or from the runner's records.
#[derive(Clone, Debug)]
pub struct RunMismatch {
    pub status: ExitStatus,
    /// Planned tests without a result.
    pub missing: BTreeSet<TestId>,
    /// Tests that ran outside the plan.
    pub unexpected: BTreeSet<TestId>,
    /// Attempts in nextest's report that bypassed the collection runner.
    pub bypassed: BTreeSet<AttemptId>,
    /// Attempts that the runner started and the report omits.
    pub unreported: BTreeSet<AttemptId>,
    /// Every test in the report, with nextest's verdict. `true` means passed.
    pub results: BTreeMap<TestId, bool>,
}

/// `None` if the plan, the report and the runner's records agree.
// @mara implements REQ-EXECUTED-SET
pub(super) fn compare(
    status: ExitStatus,
    planned: &BTreeSet<TestId>,
    results: &BTreeMap<TestId, TestResult>,
    recorded: &BTreeMap<AttemptId, PathBuf>,
) -> Option<RunMismatch> {
    let reported: BTreeSet<_> = results
        .iter()
        .flat_map(|(test, result)| {
            (1..=result.attempts).map(|number| AttemptId {
                test: test.clone(),
                number,
            })
        })
        .collect();
    let recorded: BTreeSet<_> = recorded.keys().cloned().collect();
    let mismatch = RunMismatch {
        status,
        missing: planned
            .iter()
            .filter(|test| !results.contains_key(test))
            .cloned()
            .collect(),
        unexpected: reported
            .union(&recorded)
            .map(|attempt| &attempt.test)
            .filter(|test| !planned.contains(test))
            .cloned()
            .collect(),
        bypassed: &reported - &recorded,
        unreported: &recorded - &reported,
        results: results
            .iter()
            .map(|(test, result)| (test.clone(), result.passed))
            .collect(),
    };
    let agrees = mismatch.missing.is_empty()
        && mismatch.unexpected.is_empty()
        && mismatch.bypassed.is_empty()
        && mismatch.unreported.is_empty();
    (!agrees).then_some(mismatch)
}

impl fmt::Display for RunMismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "the nextest run ({}) does not match its plan",
            self.status
        )?;
        for test in &self.missing {
            write!(f, "\n  no result: {test}")?;
        }
        for test in &self.unexpected {
            write!(f, "\n  not planned: {test}")?;
        }
        for AttemptId { test, number } in &self.bypassed {
            write!(f, "\n  bypassed collection: {test} (attempt {number})")?;
        }
        for AttemptId { test, number } in &self.unreported {
            write!(f, "\n  started without a result: {test} (attempt {number})")?;
        }
        for (test, _) in self.results.iter().filter(|(_, passed)| !**passed) {
            write!(f, "\n  failed: {test}")?;
        }
        if !self.bypassed.is_empty() {
            f.write_str(
                "\nA nextest wrapper script bypasses collection unless it sets \
                 target-runner to \"within-wrapper\" or \"around-wrapper\"",
            )?;
        }
        Ok(())
    }
}
