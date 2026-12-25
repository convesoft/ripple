//! Nextest's own account of a run, compared with the plan and the runner's records.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::io::{self, BufReader, ErrorKind};
use std::path::{Path, PathBuf};
use std::process::ExitStatus;

use quick_junit::{Report, TestCaseStatus};
use toml::Value;

use super::{AttemptId, CollectError};
use crate::baseline::store::{destination, displaced_by, overwrites};
use crate::nextest::{ConfigLayer, Nextest, TestId, TestSuite, open_file};

/// Nextest's verdict on one test.
pub(super) struct TestResult {
    pub passed: bool,
    pub attempts: u32,
}

pub(crate) struct UserReport {
    /// The active nextest profile.
    pub profile: String,
    /// `None` if the profile writes no report.
    pub path: Option<PathBuf>,
    /// Nextest creates this directory for a profile with a report, even if the report lies
    /// elsewhere and even if it only lists tests.
    store: PathBuf,
}

impl UserReport {
    /// Fail if a run would write the report over the baseline or a file that belongs to it, or
    /// create a directory in the place of one.
    // @mara implements REQ-READ-ONLY
    pub fn require_apart(&self, baseline: &Path) -> Result<(), CollectError> {
        // A run has a report even if the profile has none, since Ripple adds one.
        self.require_free(&self.store, baseline)?;
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(directory) = path.parent() {
            self.require_free(directory, baseline)?;
        }
        match overwrites(path, baseline).map_err(CollectError::Store)? {
            true => Err(self.conflict(path.clone(), baseline)),
            false => Ok(()),
        }
    }

    /// The same for a listing, which writes no report.
    // @mara implements REQ-READ-ONLY
    pub fn require_listing_apart(&self, baseline: &Path) -> Result<(), CollectError> {
        match self.path {
            Some(_) => self.require_free(&self.store, baseline),
            None => Ok(()),
        }
    }

    fn require_free(&self, directory: &Path, baseline: &Path) -> Result<(), CollectError> {
        match displaced_by(directory, baseline).map_err(CollectError::Store)? {
            Some(taken) => Err(self.conflict(taken, baseline)),
            None => Ok(()),
        }
    }

    fn conflict(&self, path: PathBuf, baseline: &Path) -> CollectError {
        CollectError::ReportConflict {
            profile: self.profile.clone(),
            path,
            baseline: baseline.into(),
        }
    }

    /// Fail if something that is not a regular file has the place of the report. Nextest would wait
    /// for a reader of a pipe, and Ripple could not read the results from a device.
    pub fn require_regular(&self) -> Result<(), CollectError> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        // Nextest first creates the missing directories, even one before a `..`.
        let file = destination(path).map_err(CollectError::Store)?;
        // Opening a pipe would already disturb a program that writes to it.
        match fs::metadata(&file) {
            Ok(found) if !found.is_file() => Err(CollectError::UnusableReport {
                profile: self.profile.clone(),
                path: file,
            }),
            _ => Ok(()),
        }
    }
}

/// Where nextest writes the JUnit report of this run.
pub(super) struct Destination {
    path: PathBuf,
    /// A tool configuration, with the name of the tool. Set unless the user's profile already
    /// writes a report.
    tool_config: Option<String>,
    /// The run whose report was there before.
    previous: Option<String>,
}

impl Destination {
    /// Use the active profile's report if it has one, so the user still gets it. Refuse one that
    /// would damage `baseline` or that is not a regular file.
    // @mara implements ADR-RUN-EVIDENCE
    // @mara implements ADR-COLLECT-REPORT
    pub fn choose(
        suite: &TestSuite,
        workspace: &Path,
        scratch: &Path,
        baseline: Option<&Path>,
    ) -> Result<Self, CollectError> {
        let report = requested(suite.nextest(), workspace)?;
        if let Some(baseline) = baseline {
            report.require_apart(baseline)?;
        }
        report.require_regular()?;
        let UserReport { profile, path, .. } = report;
        if let Some(path) = path {
            return Ok(Self {
                previous: read_report(&path).ok().and_then(|report| run_id(&report)),
                path,
                tool_config: None,
            });
        }

        let path = scratch.join("junit.xml");
        let tool_config = scratch.join("nextest.toml");
        // JSON escapes are also valid in a TOML basic string.
        let [name, file] = [profile.into(), path.to_string_lossy()].map(serde_json::Value::from);
        fs::write(
            &tool_config,
            format!("[profile.{name}.junit]\npath = {file}\n"),
        )?;
        let tool = free_tool_name(suite.nextest());
        Ok(Self {
            path,
            tool_config: Some(format!("{tool}:{}", tool_config.display())),
            previous: None,
        })
    }

    pub fn nextest_args(&self) -> impl Iterator<Item = String> {
        let config = self.tool_config.iter();
        config.flat_map(|config| ["--tool-config-file".to_owned(), config.clone()])
    }

    /// Read the report if this run wrote it. `run_ids` come from the runner's records. Without
    /// them, only the report that was there before is known to be another run's.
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

/// Nextest accepts one configuration file for each tool, and the caller can have named one `ripple`.
// @mara implements ADR-RUN-EVIDENCE
fn free_tool_name(nextest: &Nextest) -> String {
    let taken = nextest.option_values("--tool-config-file");
    let is_taken = |name: &str| {
        let prefix = format!("{name}:");
        let mut taken = taken.iter().map(|value| value.as_encoded_bytes());
        taken.any(|value| value.starts_with(prefix.as_bytes()))
    };
    let mut name = "ripple".to_owned();
    let mut number = 0;
    while is_taken(&name) {
        number += 1;
        name = format!("ripple-{number}");
    }
    name
}

fn read_report(path: &Path) -> io::Result<Report> {
    Report::deserialize(BufReader::new(open_file(path)?)).map_err(io::Error::other)
}

fn run_id(report: &Report) -> Option<String> {
    report.uuid.map(|uuid| uuid.to_string())
}

/// The report that the user's own configuration asks nextest for.
pub(crate) fn requested(nextest: &Nextest, workspace: &Path) -> io::Result<UserReport> {
    let config = nextest.nextest_config(workspace)?;
    let profile = config.profile.to_string_lossy().into_owned();
    let store = setting(&config.layers, &["store", "dir"]).unwrap_or("target/nextest");
    let store = workspace.join(store).join(&profile);
    let path = configured_report(&config.layers, &profile).map(|path| store.join(path));
    Ok(UserReport {
        profile,
        path,
        store,
    })
}

/// The first value of a setting, as nextest merges the files.
fn setting<'a>(layers: &'a [ConfigLayer], keys: &[&str]) -> Option<&'a str> {
    layers.iter().find_map(|layer| {
        let (first, rest) = keys.split_first()?;
        rest.iter()
            .try_fold(layer.table.get(*first)?, |value, key| value.get(*key))
            .and_then(Value::as_str)
    })
}

/// Resolve `junit.path` as nextest does. A wrong answer leaves the expected report absent.
fn configured_report<'a>(layers: &'a [ConfigLayer], profile: &'a str) -> Option<&'a str> {
    let setting = |keys: &[&str]| setting(layers, keys);
    let mut seen = BTreeSet::new();
    let mut current = profile;
    loop {
        if let Some(path) = setting(&["profile", current, "junit", "path"]) {
            return Some(path);
        }
        if current == "default" {
            return None;
        }
        seen.insert(current);
        current = setting(&["profile", current, "inherits"])
            .filter(|parent| !seen.contains(parent))
            .unwrap_or("default");
    }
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

/// Nextest's verdict on every test if the plan, the report and the runner's records agree. `true`
/// means passed. `recorded` is `None` for a run without the runner.
// @mara implements REQ-EXECUTED-SET
pub(super) fn compare(
    status: ExitStatus,
    planned: &BTreeSet<TestId>,
    results: BTreeMap<TestId, TestResult>,
    recorded: Option<&BTreeSet<AttemptId>>,
) -> Result<BTreeMap<TestId, bool>, Box<RunMismatch>> {
    let missing = planned.iter().filter(|test| !results.contains_key(test));
    let started = recorded.into_iter().flatten().map(|attempt| &attempt.test);
    let ran = results.keys().chain(started);
    let unexpected = ran.filter(|test| !planned.contains(test));
    let (bypassed, unreported) = recorded.map_or_else(Default::default, |recorded| {
        let reported = attempts(&results);
        (&reported - recorded, recorded - &reported)
    });
    let mismatch = RunMismatch {
        status,
        missing: missing.cloned().collect(),
        unexpected: unexpected.cloned().collect(),
        bypassed,
        unreported,
        results: results
            .into_iter()
            .map(|(test, result)| (test, result.passed))
            .collect(),
    };
    let agrees = mismatch.missing.is_empty()
        && mismatch.unexpected.is_empty()
        && mismatch.bypassed.is_empty()
        && mismatch.unreported.is_empty();
    if agrees {
        Ok(mismatch.results)
    } else {
        Err(Box::new(mismatch))
    }
}

fn attempts(results: &BTreeMap<TestId, TestResult>) -> BTreeSet<AttemptId> {
    let attempts = results.iter().flat_map(|(test, result)| {
        (1..=result.attempts).map(|number| AttemptId {
            test: test.clone(),
            number,
        })
    });
    attempts.collect()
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
