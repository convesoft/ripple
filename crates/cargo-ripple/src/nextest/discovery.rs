//! Finds the tests eligible for a nextest run and restricts a run to a subset of them.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fmt::{self, Write as _};
use std::io;
use std::path::PathBuf;
use std::process::{Command, ExitStatus};

use serde::Deserialize;
use target_spec::summaries::PlatformSummary;

use super::{TestBinaryId, TestId};
use crate::PackageName;

/// Linux rejects a single argument of 128 KiB or more.
const MAX_FILTERSET_BYTES: usize = 100 * 1024;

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

/// One test binary with all its cases, including ignored and excluded ones.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TestBinary {
    /// Cargo target name as reported by nextest. A library may differ from its package.
    pub name: String,
    pub path: PathBuf,
    pub cases: BTreeSet<String>,
}

/// The complete inventory of the requested build and the tests nextest would run from it.
#[derive(Clone, Debug)]
pub struct TestSuite {
    nextest: Nextest,
    binaries: BTreeMap<TestBinaryId, TestBinary>,
    eligible: BTreeSet<TestId>,
    platforms: Platforms,
}

/// Why a test is or is not part of the requested suite.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Presence {
    Eligible,
    /// The test exists. A profile, a filter, or its ignored status excludes it.
    Excluded,
    /// The requested build has no such test. It was removed or renamed, or the package, target,
    /// or feature options leave it out.
    Absent,
}

/// Eligible tests and the invocation that established their eligibility.
#[derive(Clone, Debug)]
pub struct TestPlan<'suite> {
    suite: &'suite TestSuite,
    tests: BTreeSet<TestId>,
}

impl Nextest {
    /// Build the tests and list them twice, with and without the requested filters.
    // @mara implements REQ-TEST-SCOPE
    // @mara implements ADR-TWO-INVENTORIES
    pub fn discover(&self) -> Result<TestSuite, DiscoveryError> {
        let (complete, platforms) =
            self.list(&["--ignore-default-filter", "--run-ignored", "all"], &[])?;
        let mut binaries = BTreeMap::new();
        let mut incomplete = Vec::new();
        for (id, suite) in complete {
            if suite.status != ListStatus::Listed || !suite.testcases.values().all(Case::matches) {
                incomplete.push(id);
                continue;
            }
            let binary = TestBinary {
                name: suite.binary_name,
                path: suite.binary_path,
                cases: suite.testcases.into_keys().collect(),
            };
            binaries.insert(id, binary);
        }
        if !incomplete.is_empty() {
            return Err(DiscoveryError::Incomplete(incomplete));
        }

        let (filtered, _) = self.list(&[], &self.filter_args)?;
        let eligible = matching_cases(&binaries, filtered)?;
        Ok(TestSuite {
            nextest: self.clone(),
            binaries,
            eligible,
            platforms,
        })
    }

    fn list(
        &self,
        scope: &[&str],
        filters: &[OsString],
    ) -> Result<(BTreeMap<TestBinaryId, ListedSuite>, Platforms), DiscoveryError> {
        let output = self
            .command("list")
            .args(["--message-format", "json"])
            .args(scope)
            .args(filters)
            .output()
            .map_err(DiscoveryError::Start)?;
        if !output.status.success() {
            return Err(DiscoveryError::Failed {
                status: output.status,
                stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            });
        }
        let list: TestList =
            serde_json::from_slice(&output.stdout).map_err(DiscoveryError::Unreadable)?;
        let suites = list.rust_suites.into_iter().map(|(nextest_id, suite)| {
            let id = TestBinaryId {
                package: PackageName(suite.package_name.clone()),
                nextest_id,
            };
            (id, suite)
        });
        Ok((suites.collect(), list.rust_build_meta.platforms))
    }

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

    /// Whether `common_args` holds an option that takes no value.
    pub(crate) fn has_flag(&self, long: &str, short: Option<char>) -> bool {
        self.common_args
            .iter()
            .filter_map(|arg| arg.to_str())
            .any(|arg| {
                // Only -v and -r combine, as in `option_values`.
                let combined = arg.strip_prefix('-').filter(|flags| {
                    !flags.is_empty() && flags.chars().all(|flag| matches!(flag, 'v' | 'r'))
                });
                arg == long
                    || short
                        .zip(combined)
                        .is_some_and(|(short, flags)| flags.contains(short))
            })
    }

    /// The values of an option in `common_args`, written as two arguments or one.
    pub(crate) fn option_values(&self, long: &str, short: Option<char>) -> Vec<OsString> {
        let mut values = Vec::new();
        let mut args = self.common_args.iter();
        while let Some(arg) = args.next() {
            let Some(text) = arg.to_str() else { continue };
            if text == long {
                values.extend(args.next().cloned());
            } else if let Some(value) = text.strip_prefix(long).and_then(|v| v.strip_prefix('=')) {
                values.push(value.into());
            } else if let (Some(short), Some(flags)) = (short, text.strip_prefix('-')) {
                // Only -v and -r take no value in both list and run. Don't mistake the
                // P in a package or feature name (-pParser, -FPretty) for a profile.
                let Some(value) = flags.trim_start_matches(['v', 'r']).strip_prefix(short) else {
                    continue;
                };
                if value.is_empty() {
                    values.extend(args.next().cloned());
                } else {
                    values.push(value.strip_prefix('=').unwrap_or(value).into());
                }
            }
        }
        values
    }

    fn command(&self, subcommand: &str) -> Command {
        let mut command = self.cargo();
        command
            .args(["nextest", subcommand])
            .args(&self.common_args);
        command
    }

    // Nextest accepts one execution option among the libtest filters after `--`.
    fn no_capture(&self) -> bool {
        let mut args = self
            .filter_args
            .iter()
            .skip_while(|arg| *arg != "--")
            .skip(1);
        while let Some(arg) = args.next() {
            match arg.to_str() {
                Some("--") => break,
                Some("--skip") => {
                    args.next();
                }
                Some("--nocapture" | "--no-capture") => return true,
                _ => {}
            }
        }
        false
    }
}

impl TestSuite {
    /// Every binary in the requested build, including those the filters skip.
    pub fn binaries(&self) -> &BTreeMap<TestBinaryId, TestBinary> {
        &self.binaries
    }

    pub fn eligible(&self) -> &BTreeSet<TestId> {
        &self.eligible
    }

    pub(crate) fn nextest(&self) -> &Nextest {
        &self.nextest
    }

    /// The identity behind an ID that nextest reports. An ID starts with its package name, which
    /// also names a binary outside the inventory.
    pub(crate) fn binary_id(&self, nextest_id: &str) -> TestBinaryId {
        let known = self.binaries.keys().find(|id| id.nextest_id == nextest_id);
        known.cloned().unwrap_or_else(|| TestBinaryId {
            package: PackageName(nextest_id.split("::").next().unwrap_or(nextest_id).into()),
            nextest_id: nextest_id.into(),
        })
    }

    pub(crate) fn platforms(&self) -> &Platforms {
        &self.platforms
    }

    pub fn presence(&self, test: &TestId) -> Presence {
        if self.eligible.contains(test) {
            Presence::Eligible
        } else if self
            .binaries
            .get(&test.binary)
            .is_some_and(|binary| binary.cases.contains(&test.name))
        {
            Presence::Excluded
        } else {
            Presence::Absent
        }
    }

    /// The eligible tests that satisfy `filterset`. Nextest evaluates it against the requested build
    /// without the user's filters, since a second `-E` would widen them.
    // @mara implements REQ-TEST-SCOPE
    pub fn matching(&self, filterset: &str) -> Result<BTreeSet<TestId>, DiscoveryError> {
        let scope = ["--ignore-default-filter", "--run-ignored", "all"];
        let (filtered, _) = self
            .nextest
            .list(&scope, &["-E".into(), filterset.into()])?;
        let mut tests = matching_cases(&self.binaries, filtered)?;
        tests.retain(|test| self.eligible.contains(test));
        Ok(tests)
    }

    /// Keep the selected tests that are eligible. Drop excluded and stale identities.
    pub fn plan<'a>(&self, selected: impl IntoIterator<Item = &'a TestId>) -> TestPlan<'_> {
        TestPlan {
            suite: self,
            tests: selected
                .into_iter()
                .filter(|test| self.eligible.contains(test))
                .cloned()
                .collect(),
        }
    }
}

impl TestPlan<'_> {
    pub fn tests(&self) -> &BTreeSet<TestId> {
        &self.tests
    }

    pub(crate) fn suite(&self) -> &TestSuite {
        self.suite
    }

    /// The `cargo nextest run` command for exactly this plan. The caller can append options that
    /// do not filter tests. For an empty plan, nextest runs nothing and exits with status 4.
    // @mara implements ADR-EXACT-EXECUTION
    // @mara implements ADR-TWO-INVENTORIES
    pub fn run_command(&self) -> Command {
        let mut command = self.suite.nextest.command("run");
        command.args(["--ignore-default-filter", "--run-ignored", "all"]);
        if self.suite.nextest.no_capture() {
            command.arg("--no-capture");
        }
        for filterset in filtersets(&self.tests) {
            command.args(["-E", &filterset]);
        }
        command
    }
}

/// The cases that a filtered listing of the same build matches.
fn matching_cases(
    binaries: &BTreeMap<TestBinaryId, TestBinary>,
    mut filtered: BTreeMap<TestBinaryId, ListedSuite>,
) -> Result<BTreeSet<TestId>, DiscoveryError> {
    let mut matching = BTreeSet::new();
    for (id, binary) in binaries {
        let Some(suite) = filtered
            .remove(id)
            .filter(|s| s.binary_path == binary.path && s.binary_name == binary.name)
        else {
            return Err(DiscoveryError::Changed(id.clone()));
        };
        // Only a skipped binary can omit its cases. A listed binary retains mismatches.
        if suite.status != ListStatus::Listed && suite.testcases.is_empty() {
            continue;
        }
        if suite.status != ListStatus::Listed || suite.testcases.keys().ne(binary.cases.iter()) {
            return Err(DiscoveryError::Changed(id.clone()));
        }
        for (name, case) in suite.testcases {
            if case.matches() {
                matching.insert(TestId {
                    binary: id.clone(),
                    name,
                });
            }
        }
    }
    if let Some((id, _)) = filtered.pop_first() {
        return Err(DiscoveryError::Changed(id));
    }
    Ok(matching)
}

/// Expressions whose union is exactly `tests`.
fn filtersets(tests: &BTreeSet<TestId>) -> Vec<String> {
    let mut sets: Vec<String> = Vec::new();
    let mut previous = None;
    for test in tests {
        let case = format!("test(={})", escape(&test.name));
        match sets.last_mut() {
            Some(set)
                if previous == Some(&test.binary)
                    && set.len() + case.len() < MAX_FILTERSET_BYTES =>
            {
                set.push_str(" + ");
                set.push_str(&case);
            }
            _ => {
                if let Some(set) = sets.last_mut() {
                    set.push(')');
                }
                let binary = escape(&test.binary.nextest_id);
                sets.push(format!("binary_id(={binary}) & ({case}"));
            }
        }
        previous = Some(&test.binary);
    }
    match sets.last_mut() {
        Some(set) => set.push(')'),
        None => sets.push("none()".into()),
    }
    sets
}

/// Custom harnesses can put filterset syntax in a test name.
fn escape(name: &str) -> String {
    let mut escaped = String::with_capacity(name.len());
    for c in name.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '_' | ':' | '-') {
            escaped.push(c);
        } else {
            write!(escaped, "\\u{{{:x}}}", u32::from(c)).expect("a String accepts all writes");
        }
    }
    escaped
}

/// Discovery found no trustworthy suite. It never stands for an empty one.
#[derive(Debug)]
pub enum DiscoveryError {
    Start(io::Error),
    /// A build, configuration, filter, or test binary failed.
    Failed {
        status: ExitStatus,
        stderr: String,
    },
    Unreadable(serde_json::Error),
    /// The unfiltered listing left out cases of these binaries.
    Incomplete(Vec<TestBinaryId>),
    /// The two listings disagree about this binary.
    Changed(TestBinaryId),
}

impl fmt::Display for DiscoveryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Start(error) => write!(f, "could not start cargo nextest: {error}"),
            Self::Failed { status, stderr } => {
                write!(f, "cargo nextest list failed ({status}):\n{stderr}")
            }
            Self::Unreadable(error) => {
                write!(f, "could not read the nextest inventory: {error}")
            }
            Self::Incomplete(binaries) => {
                f.write_str("the nextest inventory omits tests from")?;
                for (index, binary) in binaries.iter().enumerate() {
                    let separator = if index == 0 { " " } else { ", " };
                    write!(f, "{separator}{}", binary.nextest_id)?;
                }
                f.write_str(". Move test filters out of the common arguments")
            }
            Self::Changed(binary) => write!(
                f,
                "{} changed during discovery. Run discovery again",
                binary.nextest_id
            ),
        }
    }
}

impl std::error::Error for DiscoveryError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Start(error) => Some(error),
            Self::Unreadable(error) => Some(error),
            Self::Failed { .. } | Self::Incomplete(_) | Self::Changed(_) => None,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
struct TestList {
    rust_build_meta: BuildMeta,
    rust_suites: BTreeMap<String, ListedSuite>,
}

#[derive(Deserialize)]
struct BuildMeta {
    platforms: Platforms,
}

/// Where nextest runs tests. Without `--target`, `targets` is empty.
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Platforms {
    pub host: BuildPlatform,
    pub targets: Vec<BuildPlatform>,
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct BuildPlatform {
    pub platform: PlatformSummary,
    pub libdir: LibraryDirectory,
}

/// The toolchain's `lib/rustlib/<triple>/lib`.
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct LibraryDirectory {
    pub path: Option<PathBuf>,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
struct ListedSuite {
    package_name: String,
    binary_name: String,
    binary_path: PathBuf,
    status: ListStatus,
    testcases: BTreeMap<String, Case>,
}

/// An unknown status fails to parse, so a new kind of omission cannot pass unnoticed.
#[derive(Deserialize, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
enum ListStatus {
    Listed,
    Skipped,
    SkippedDefaultFilter,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Case {
    filter_match: FilterMatch,
}

impl Case {
    fn matches(&self) -> bool {
        matches!(self.filter_match, FilterMatch::Matches)
    }
}

#[derive(Deserialize)]
#[serde(tag = "status", rename_all = "kebab-case")]
enum FilterMatch {
    Matches,
    Mismatch,
}
