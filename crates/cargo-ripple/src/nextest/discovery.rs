//! Finds the tests eligible for a nextest run and restricts a run to a subset of them.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fmt::{self, Write as _};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};

use serde::Deserialize;
use target_spec::summaries::PlatformSummary;

use super::options::Options;
use super::{Nextest, NextestConfig, TestBinaryId, TestId};
use crate::PackageName;
use crate::collection::{CollectError, requested};
use crate::process;

/// A longer plan goes into a file. Linux rejects one argument of 128 KiB, and limits all arguments
/// and the environment together.
const MAX_ARGUMENT_BYTES: usize = 100 * 1024;

/// One test binary with all its cases, including ignored and excluded ones.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TestBinary {
    /// Cargo target name as reported by nextest. A library may differ from its package.
    pub name: String,
    pub path: PathBuf,
    pub cases: BTreeSet<String>,
}

/// A baseline that no listing may damage.
#[derive(Clone, Debug)]
pub(crate) struct Protected {
    pub baseline: PathBuf,
    /// The root of the Cargo workspace.
    pub workspace: PathBuf,
}

/// The complete inventory of the requested build and the tests nextest would run from it.
#[derive(Clone, Debug)]
pub struct TestSuite {
    nextest: Nextest,
    protected: Option<Protected>,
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
        self.discover_beside(None)
    }

    /// The same, unless a listing would damage the baseline. This also holds for each later listing
    /// of the suite.
    pub(crate) fn discover_beside(
        &self,
        protected: Option<Protected>,
    ) -> Result<TestSuite, DiscoveryError> {
        self.require_own_build()
            .map_err(DiscoveryError::Unsupported)?;
        let scope = ["--ignore-default-filter", "--run-ignored", "all"];
        let (complete, platforms) = self.list(protected.as_ref(), &scope, &[])?;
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

        let (filtered, _) = self.list(protected.as_ref(), &[], &self.filter_args)?;
        let eligible = matching_cases(&binaries, filtered, self.omits_binaries())?;
        Ok(TestSuite {
            nextest: self.clone(),
            protected,
            binaries,
            eligible,
            platforms,
        })
    }

    /// Every listing starts here. A build script in an earlier one can have changed the
    /// configuration, so each one checks it again.
    // @mara implements REQ-READ-ONLY
    fn list(
        &self,
        protected: Option<&Protected>,
        scope: &[&str],
        filters: &[OsString],
    ) -> Result<(BTreeMap<TestBinaryId, ListedSuite>, Platforms), DiscoveryError> {
        if let Some(protected) = protected {
            let report = requested(self, &protected.workspace);
            let report = report.map_err(DiscoveryError::Unsupported)?;
            let apart = report.require_listing_apart(&protected.baseline);
            apart.map_err(|error| DiscoveryError::Conflict(Box::new(error)))?;
        }
        let mut command = self.command("list");
        command
            .args(["--message-format", "json"])
            .args(scope)
            .args(filters);
        let output = process::output(&mut command).map_err(DiscoveryError::Start)?;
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

    fn command(&self, subcommand: &str) -> Command {
        let mut command = self.cargo();
        command
            .args(["nextest", subcommand])
            .args(&self.common_args);
        command
    }

    /// Whether the filtered listing can lack whole binaries of the complete one.
    fn omits_binaries(&self) -> bool {
        let end = self.filter_args.iter().position(|arg| arg == "--");
        let options = &self.filter_args[..end.unwrap_or(self.filter_args.len())];
        Options::parse(options).has("--platform-filter")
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

    /// Those of `tests` that satisfy `filterset`. Nextest evaluates it against the requested build
    /// without the user's filters, since a second `-E` would widen them.
    // @mara implements REQ-TEST-SCOPE
    pub fn matching(
        &self,
        filterset: &str,
        tests: &BTreeSet<TestId>,
    ) -> Result<BTreeSet<TestId>, DiscoveryError> {
        let scope = ["--ignore-default-filter", "--run-ignored", "all"];
        let (filtered, _) = self.nextest.list(
            self.protected.as_ref(),
            &scope,
            &["-E".into(), filterset.into()],
        )?;
        let mut matching = matching_cases(&self.binaries, filtered, false)?;
        matching.retain(|test| tests.contains(test));
        Ok(matching)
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

    /// The configuration that nextest would use now. `workspace` is the root of the Cargo workspace.
    pub fn nextest_config(&self, workspace: &Path) -> io::Result<NextestConfig> {
        self.suite.nextest.nextest_config(workspace)
    }

    /// The `cargo nextest run` command for exactly this plan. The caller can append options that
    /// do not filter tests. For an empty plan, nextest runs nothing and exits with status 4.
    ///
    /// `config` comes from [`Self::nextest_config`]. The command can need a file in `scratch`, so
    /// this directory has to exist until nextest exits. Use it for one command.
    // @mara implements ADR-EXACT-EXECUTION
    // @mara implements ADR-TWO-INVENTORIES
    pub fn run_command(&self, config: &NextestConfig, scratch: &Path) -> io::Result<Command> {
        let nextest = &self.suite.nextest;
        let sets = filtersets(&self.tests);
        let mut command = if sets.iter().map(String::len).sum::<usize>() < MAX_ARGUMENT_BYTES {
            let mut command = nextest.command("run");
            command.arg("--ignore-default-filter");
            for filterset in &sets {
                command.args(["-E", filterset]);
            }
            command
        } else {
            let file = scratch.join("plan.toml");
            let restricted = nextest.with_default_filter(config, &union(&sets), &file)?;
            restricted.command("run")
        };
        command.args(["--run-ignored", "all"]);
        if nextest.no_capture() {
            command.arg("--no-capture");
        }
        Ok(command)
    }
}

/// The cases that a filtered listing of the same build matches. A missing binary is an error unless
/// the listing `omits_binaries`.
fn matching_cases(
    binaries: &BTreeMap<TestBinaryId, TestBinary>,
    mut filtered: BTreeMap<TestBinaryId, ListedSuite>,
    omits_binaries: bool,
) -> Result<BTreeSet<TestId>, DiscoveryError> {
    let mut matching = BTreeSet::new();
    for (id, binary) in binaries {
        let found = filtered.remove(id);
        if found.is_none() && omits_binaries {
            continue;
        }
        let Some(suite) =
            found.filter(|s| s.binary_path == binary.path && s.binary_name == binary.name)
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

/// Expressions whose union is exactly `tests`, one for each binary.
fn filtersets(tests: &BTreeSet<TestId>) -> Vec<String> {
    let mut cases: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for test in tests {
        let case = format!("test(={})", escape(&test.name));
        cases.entry(&test.binary).or_default().push(case);
    }
    if cases.is_empty() {
        return vec!["none()".into()];
    }
    let sets = cases.into_iter().map(|(binary, cases)| {
        let binary = escape(&binary.nextest_id);
        format!("binary_id(={binary}) & {}", union(&cases))
    });
    sets.collect()
}

/// Nested in halves, since a long flat expression overflows nextest's stack.
fn union(sets: &[String]) -> String {
    match sets {
        [set] => format!("({set})"),
        _ => {
            let (left, right) = sets.split_at(sets.len() / 2);
            format!("({} + {})", union(left), union(right))
        }
    }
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
    /// Ripple cannot work with this request.
    Unsupported(io::Error),
    /// The listing would damage the baseline, or nothing shows whether it would.
    Conflict(Box<CollectError>),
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
            Self::Unsupported(error) => error.fmt(f),
            Self::Conflict(error) => error.fmt(f),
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
            Self::Unsupported(error) | Self::Start(error) => Some(error),
            Self::Unreadable(error) => Some(error),
            Self::Conflict(error) => Some(error),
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
