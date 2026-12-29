//! Decides which eligible tests a set of changes selects. `select`, `run`, and `collect --diff`
//! share this answer.
//!
//! Nothing here reads a file or starts a process. The caller supplies plain values, and the list of
//! eligible tests only when the answer needs one.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use crate::PackageName;
use crate::baseline::{Baseline, Gaps, ScriptInputs, TestCoverage};
use crate::build::ArtifactId;
use crate::config::{LocalPackages, RuleMatch};
use crate::items::changes::{SourceChanges, Uncertainty};
use crate::items::rust::Reach;
use crate::items::workspace::{Input, InputChange};
use crate::items::{ItemHash, ItemId, SourcePath};
use crate::nextest::TestId;

/// What the first step compares. The baseline must be compatible: its path base and its context
/// equal the current ones.
#[derive(Clone, Copy, Debug)]
pub struct Comparison<'a> {
    pub baseline: &'a Baseline,
    /// The inputs now, as in [`WorkspaceSnapshot::inputs`].
    ///
    /// [`WorkspaceSnapshot::inputs`]: crate::items::workspace::WorkspaceSnapshot::inputs
    pub current: &'a BTreeMap<SourcePath, Input>,
    /// How `current` differs from the inputs of the baseline.
    pub changes: &'a BTreeMap<SourcePath, InputChange>,
    /// The files that the current context read. The contexts are equal, so no change to one of
    /// these files matters.
    pub context_files: &'a BTreeSet<SourcePath>,
    /// The changed paths that a rule matches, from [`Configuration::explained`].
    ///
    /// [`Configuration::explained`]: crate::config::Configuration::explained
    pub explained: &'a BTreeSet<SourcePath>,
    /// Those that only rules with the filterset `none()` match, from [`Configuration::silencing`].
    ///
    /// [`Configuration::silencing`]: crate::config::Configuration::silencing
    pub silencing: &'a BTreeMap<SourcePath, Vec<String>>,
    /// The changed paths that are a link in [`Baseline::links`] and lead elsewhere now.
    pub relinked: &'a BTreeSet<SourcePath>,
    pub packages: &'a LocalPackages,
}

/// What the second step needs from the requested build.
#[derive(Clone, Debug)]
pub struct Listing {
    /// The tests to judge. A refresh adds the stored tests that the request excludes.
    pub eligible: BTreeSet<TestId>,
    /// From [`Configuration::matches`] with every changed path.
    ///
    /// [`Configuration::matches`]: crate::config::Configuration::matches
    pub rules: Vec<RuleMatch>,
}

#[derive(Clone, Debug)]
pub struct Selection<'a> {
    /// Every changed path.
    pub changes: BTreeMap<&'a SourcePath, PathEffect<'a>>,
    pub answer: Answer<'a>,
}

#[derive(Clone, Debug)]
pub enum Answer<'a> {
    /// A changed path is unbounded, so run whatever the caller requested.
    FullSuite,
    Tests {
        /// Every selected test. An eligible test that is not here has no reason to run.
        tests: BTreeMap<TestId, Reasons<'a>>,
        /// The rules that [`Reason::PathRule`] refers to.
        rules: Vec<RuleMatch>,
    },
}

/// What a changed path can affect.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PathEffect<'a> {
    pub effect: Effect<'a>,
    /// The stored tests with hits in the path, eligible or not.
    pub covering: BTreeSet<&'a TestId>,
    /// Every program that those tests ran.
    pub programs: BTreeSet<&'a ArtifactId>,
    /// Whether the change is uncertain only because build scripts read the path, or because the
    /// compilation of other packages can call its code. The tests that ran code in it then need no
    /// other reason than what they recorded.
    pub only_scripts: bool,
    /// Whether the path is a link that leads elsewhere now. Hits name only the file behind it.
    pub relinked: bool,
    /// The rules that keep packages out of the effect although the build shows that they depend on
    /// the path. Empty if no rule does.
    pub silenced_by: &'a [String],
}

impl PathEffect<'_> {
    pub fn is_unbounded(&self) -> bool {
        matches!(self.effect, Effect::Unbounded { .. })
    }
}

/// From the narrowest to the widest. The two widest have at least one cause.
// @mara implements ADR-CHANGE-EFFECTS
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Effect<'a> {
    Harmless,
    /// Only tests that recorded what differs, and those that a rule adds.
    Tests,
    Packages {
        causes: BTreeSet<Cause>,
        /// The package of the path, those that [`Baseline::compiled`] holds for it, and the local
        /// packages that depend on them.
        packages: BTreeSet<&'a PackageName>,
    },
    Unbounded {
        causes: BTreeSet<Cause>,
    },
}

impl Effect<'_> {
    /// Whether this selects tests by package that `other` does not.
    fn exceeds(&self, other: &Self) -> bool {
        match (self, other) {
            (_, Self::Unbounded { .. }) => false,
            (Self::Unbounded { .. }, _) => true,
            (Self::Packages { packages, .. }, Self::Packages { packages: kept, .. }) => {
                !packages.is_subset(kept)
            }
            (Self::Packages { packages, .. }, _) => !packages.is_empty(),
            (Self::Harmless | Self::Tests, _) => false,
        }
    }
}

/// Why a change can affect more than the tests with hits in it.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Cause {
    /// A version of the file does not parse.
    Unparsed,
    /// Code outside every function differs, or a compiled file that Ripple does not parse. Or a
    /// link to a Rust file leads elsewhere.
    OutsideFunctions,
    /// Unchanged code can resolve a name to a new function.
    AddedFunction,
    /// What decides whether a call resolves to a function differs.
    Resolution,
    /// Code that differs, or that moved and can observe it, can run during compilation. Or a build
    /// script reads the file.
    CompileTime,
    /// An attribute macro receives such a function.
    AttributeMacro,
    /// The body of such a function holds an `impl`, a macro, or an `extern` block.
    LocalDeclaration,
    /// Code outside every function moved and can observe its position.
    Position,
    /// The path is no Rust file, and no hit, rule, or context input accounts for it.
    Unexplained,
}

/// Why a test is selected. There is always at least one reason.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Reasons<'a>(Vec<Reason<'a>>);

impl<'a> Reasons<'a> {
    /// `None` without a reason.
    fn new(reasons: Vec<Reason<'a>>) -> Option<Self> {
        (!reasons.is_empty()).then_some(Self(reasons))
    }

    pub fn as_slice(&self) -> &[Reason<'a>] {
        &self.0
    }
}

// @mara implements ADR-CHANGE-EFFECTS
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Reason<'a> {
    /// The test recorded these functions of one file, and they differ. The file can be unchanged
    /// since the last refresh if the evidence of the test is older.
    ChangedItem {
        path: &'a SourcePath,
        items: BTreeSet<&'a ItemId>,
    },
    /// The test has hits in this changed file that name no function, and more than comments or
    /// formatting differs.
    ChangedFile {
        path: &'a SourcePath,
    },
    /// The change can reach the package of the test, or the test ran code in the file. One reason
    /// stands for each cause.
    UncertainChange {
        path: &'a SourcePath,
        cause: Cause,
    },
    /// An index into the `rules` of [`Answer::Tests`], which hold the paths.
    PathRule {
        matched: usize,
    },
    /// The baseline has no evidence for the test.
    NewTest,
    CoverageGap {
        gaps: &'a Gaps,
    },
}

/// The caller could not list the tests. The first step still has its result.
#[derive(Clone, Debug)]
pub struct Unlisted<'a, E> {
    /// Every changed path.
    pub changes: BTreeMap<&'a SourcePath, PathEffect<'a>>,
    pub error: E,
}

/// Give each changed path its effect. If all are bounded, call `list` and judge each eligible test.
/// `list` usually builds the tests, so an unbounded change reaches it only if a rule matches. A
/// wrong filterset is then an error, although the full suite would run.
// @mara implements ADR-CHANGE-EFFECTS
// @mara implements REQ-INPUT-RULES
pub fn select<'a, E>(
    comparison: Comparison<'a>,
    list: impl FnOnce() -> Result<Listing, E>,
) -> Result<Selection<'a>, Unlisted<'a, E>> {
    let Effects { paths, differing } = Effects::of(comparison);
    let is_unbounded = paths.values().any(PathEffect::is_unbounded);
    let answer = if is_unbounded && comparison.explained.is_empty() {
        Answer::FullSuite
    } else {
        let Listing { eligible, rules } = match list() {
            Ok(listing) => listing,
            Err(error) => {
                let changes = paths;
                return Err(Unlisted { changes, error });
            }
        };
        let tests = eligible.into_iter().filter_map(|test| {
            let reasons = reasons(&test, comparison.baseline, &paths, &differing, &rules);
            Some((test, Reasons::new(reasons)?))
        });
        match is_unbounded {
            true => Answer::FullSuite,
            false => Answer::Tests {
                tests: tests.collect(),
                rules,
            },
        }
    };
    Ok(Selection {
        changes: paths,
        answer,
    })
}

/// The functions of each stored test that differ from what it recorded.
type Differing<'a> = BTreeMap<&'a TestId, BTreeSet<&'a ItemId>>;

/// The result of the first step.
struct Effects<'a> {
    paths: BTreeMap<&'a SourcePath, PathEffect<'a>>,
    differing: Differing<'a>,
}

impl<'a> Effects<'a> {
    // @mara implements REQ-ITEM-CHANGES
    fn of(comparison: Comparison<'a>) -> Self {
        let Comparison {
            baseline, changes, ..
        } = comparison;
        let now = definitions(comparison.current.values());
        let edited = changes.keys().filter_map(|path| baseline.inputs.get(path));
        let before = definitions(edited);

        let mut causes = BTreeMap::<_, BTreeSet<_>>::new();
        // Functions that differ although their hashes may not.
        let mut same_hash = BTreeSet::new();
        for (path, change) in changes {
            let Some(rust) = change.rust() else { continue };
            for uncertainty in &rust.uncertain {
                match reach(uncertainty) {
                    Bound::Recorded(item) => drop(same_hash.insert(item)),
                    Bound::Package(cause) => drop(causes.entry(path).or_default().insert(cause)),
                }
            }
            // The definitions behind an ID can move between `impl` blocks under opposite `cfg`s.
            let moved = rust.changed.iter().chain(&rust.ambiguous);
            same_hash.extend(moved.filter(|id| before.get(id) == now.get(id)));
        }

        let mut covered = BTreeMap::<_, (BTreeSet<_>, BTreeSet<_>)>::new();
        let mut differing = Differing::new();
        for (test, evidence) in &baseline.tests {
            let Some(hits) = evidence.coverage.known() else {
                continue;
            };
            let sources: BTreeSet<_> = hits
                .sources()
                .filter(|path| changes.contains_key(path))
                .collect();
            for path in sources {
                let (tests, programs) = covered.entry(path).or_default();
                tests.insert(test);
                programs.extend(&hits.programs);
            }
            let differs = |(id, recorded): &(&ItemId, &BTreeSet<ItemHash>)| {
                let same = now
                    .get(id)
                    .is_some_and(|now| now.iter().copied().eq(*recorded));
                !same || same_hash.contains(id)
            };
            let items: BTreeSet<_> = hits
                .items
                .iter()
                .filter(differs)
                .map(|(id, _)| id)
                .collect();
            if !items.is_empty() {
                differing.insert(test, items);
            }
        }

        let paths = changes.iter().map(|(path, change)| {
            let causes = causes.remove(path).unwrap_or_default();
            let (covering, programs) = covered.remove(path).unwrap_or_default();
            let edit = Edit::new(comparison, path, change, causes, !covering.is_empty());
            let (
                Extent {
                    effect,
                    only_scripts,
                },
                silenced_by,
            ) = edit.judge();
            let effect = PathEffect {
                effect,
                covering,
                programs,
                only_scripts,
                relinked: comparison.relinked.contains(path),
                silenced_by,
            };
            (path, effect)
        });
        Self {
            paths: paths.collect(),
            differing,
        }
    }
}

/// The packages that the build shows to depend on a path, by directory. Rules play no part here.
#[derive(Clone, Debug)]
struct BuildEvidence<'a> {
    /// They compile the file, as in [`Baseline::compiled`].
    compiled: BTreeSet<&'a Path>,
    /// They can run code of the file during compilation.
    running: BTreeSet<&'a Path>,
    /// A build script of theirs reads the file.
    reading: BTreeSet<&'a Path>,
    /// Their build script or procedural macro can call the file as part of a library.
    calling: BTreeSet<&'a Path>,
}

impl BuildEvidence<'_> {
    fn is_empty(&self) -> bool {
        self.compiled.is_empty()
            && self.running.is_empty()
            && self.reading.is_empty()
            && self.calling.is_empty()
    }
}

struct Extent<'a> {
    effect: Effect<'a>,
    /// As in [`PathEffect::only_scripts`].
    only_scripts: bool,
}

/// One changed path, with what holds for it whatever the rules say.
struct Edit<'a> {
    comparison: Comparison<'a>,
    path: &'a SourcePath,
    change: &'a InputChange,
    /// Why changed Rust code can reach further than its hits.
    causes: BTreeSet<Cause>,
    has_hits: bool,
    /// Whether it is a link that led or leads to Rust and leads elsewhere now.
    other_code: bool,
    /// Hits, the extension `rs`, and the source of a build script show that a file is code.
    is_data: bool,
}

impl<'a> Edit<'a> {
    fn new(
        comparison: Comparison<'a>,
        path: &'a SourcePath,
        change: &'a InputChange,
        causes: BTreeSet<Cause>,
        has_hits: bool,
    ) -> Self {
        let is_rust = change.rust().is_some();
        let link = comparison.baseline.links.get(path);
        let other_code = comparison.relinked.contains(path)
            && link.is_some_and(|link| link.leads_to_rust || is_rust);
        let mut packages = comparison.packages.0.values();
        let is_script = packages.any(|package| package.compile_time.contains(path.as_path()));
        Self {
            comparison,
            path,
            change,
            causes,
            has_hits,
            other_code,
            is_data: !(has_hits || is_rust || other_code || is_script),
        }
    }

    /// How far the path reaches, and the rules that silence it. The build evidence counts first.
    /// Only rules with the filterset `none()` take from it. Any other rule accounts only for data
    /// without such evidence.
    // @mara implements ADR-CHANGE-EFFECTS
    // @mara implements REQ-INPUT-RULES
    fn judge(&self) -> (Extent<'a>, &'a [String]) {
        let evidence = self.evidence();
        let explained = self.is_data && self.comparison.explained.contains(self.path);
        let rules = self.comparison.silencing.get(self.path);
        let Some(rules) = rules.filter(|_| !evidence.is_empty()) else {
            let explained = explained && evidence.is_empty();
            return (self.reach(evidence, explained), &[]);
        };
        let mut left = evidence.clone();
        left.reading = self.readers(true);
        if self.is_data {
            left.compiled.clear();
            left.running.clear();
        }
        let whole = self.reach(evidence, false);
        let left = self.reach(left, explained);
        // Code can keep every package that the evidence names. The rules then silence nothing.
        let silenced = whole.effect.exceeds(&left.effect);
        (left, if silenced { rules } else { &[] })
    }

    fn evidence(&self) -> BuildEvidence<'a> {
        let Comparison {
            baseline, packages, ..
        } = self.comparison;
        let compiled = baseline.compiled.get(self.path).into_iter().flatten();
        let compiled: BTreeSet<_> = compiled.map(PathBuf::as_path).collect();
        // Such code leaves no hit in any test.
        let mut running = BTreeSet::new();
        if self.code_differs() {
            running.extend(packages.compiling_with(self.path));
            // Any other file can be data, and it reaches these packages without this.
            if self.change.rust().is_some() {
                let is_macro = |directory: &&Path| {
                    let package = packages.0.get(*directory);
                    package.is_some_and(|package| package.proc_macro)
                };
                running.extend(compiled.iter().copied().filter(is_macro));
            }
        }
        BuildEvidence {
            compiled,
            running,
            reading: self.readers(false),
            calling: match self.code_differs() {
                true => packages.calling(self.path),
                false => BTreeSet::new(),
            },
        }
    }

    fn code_differs(&self) -> bool {
        !self.change.rust().is_some_and(SourceChanges::is_empty)
    }

    /// `explained` says that rules account for the path.
    fn reach(&self, evidence: BuildEvidence<'a>, explained: bool) -> Extent<'a> {
        let Comparison {
            baseline, packages, ..
        } = self.comparison;
        let path = self.path;
        let mut causes = self.causes.clone();
        // An unlisted file only matters to the scripts that read it.
        let unlisted =
            !baseline.inputs.contains_key(path) && !self.comparison.current.contains_key(path);
        let is_compiled = !evidence.compiled.is_empty();
        let mut reached = evidence.compiled;
        if !evidence.running.is_empty() {
            reached.extend(evidence.running);
            causes.insert(Cause::CompileTime);
        }
        let bounded = match self.change.rust() {
            _ if self.other_code => {
                causes.insert(Cause::OutsideFunctions);
                Effect::Tests
            }
            Some(rust) if rust.is_empty() => Effect::Harmless,
            Some(_) => Effect::Tests,
            None if unlisted => Effect::Tests,
            None if self.has_hits || self.comparison.context_files.contains(path) => {
                causes.extend(is_compiled.then_some(Cause::OutsideFunctions));
                match self.has_hits {
                    true => Effect::Tests,
                    false => Effect::Harmless,
                }
            }
            None => {
                causes.extend((!explained).then_some(Cause::Unexplained));
                Effect::Tests
            }
        };
        let directory = packages.directory_of(path);
        // Hits show that the file is code, and the build shows which packages compile it.
        let known = self.change.rust().is_none()
            && self.has_hits
            && is_compiled
            && causes == BTreeSet::from([Cause::OutsideFunctions]);
        let mut readers = evidence.reading;
        readers.extend(evidence.calling);
        // Without another cause, the change reaches only these packages. Any other package that
        // compiles the file or depends on a library recorded its functions.
        let only_scripts = causes.is_empty() && !readers.is_empty();
        let is_bounded = only_scripts || known || directory.is_some();
        if only_scripts {
            // Hits name everything that differs in the packages that compile the file.
            reached.clear();
        } else {
            reached.extend(directory);
        }
        if !readers.is_empty() {
            causes.insert(Cause::CompileTime);
        }
        let is_local = |directory: &&Path| packages.0.contains_key(*directory);
        let effect = match is_bounded && readers.iter().all(is_local) {
            _ if causes.is_empty() => bounded,
            false => Effect::Unbounded { causes },
            true => {
                reached.extend(readers);
                let reached = reached.into_iter();
                let reached = reached.flat_map(|directory| packages.with_dependents(directory));
                Effect::Packages {
                    causes,
                    packages: reached.collect(),
                }
            }
        };
        Extent {
            effect,
            only_scripts,
        }
    }

    /// The directories of the packages with a build script that reads this changed file, or only
    /// of those with a script that compiles its code.
    // @mara implements ADR-CHANGE-EFFECTS
    // @mara implements REQ-UNCERTAIN-CHANGES
    fn readers(&self, only_code: bool) -> BTreeSet<&'a Path> {
        let nearest = self.comparison.packages.directory_of(self.path);
        let code_differs = self.code_differs();
        let file = self.path.as_path();
        let reads = |directory: &Path, script: &ScriptInputs| {
            let (root, module) = (script.roots.contains(file), script.modules.contains(file));
            if only_code {
                return (root || module) && code_differs && file.extension() == Some("rs".as_ref());
            }
            let mut named = script.named.iter();
            root && code_differs
                // Such a file can be the text of `include_str!`.
                || module
                || named.any(|named| file.starts_with(named))
                // Cargo also starts such a script again after an edit to a Rust file. That would
                // select the whole package each time.
                || script.names_nothing
                    && nearest == Some(directory)
                    && self.change.rust().is_none()
        };
        let scripts = self.comparison.baseline.scripts.packages.iter();
        let scripts = scripts.map(|(directory, script)| (directory.as_path(), script));
        let reading = scripts.filter(|(directory, script)| reads(directory, script));
        reading.map(|(directory, _)| directory).collect()
    }
}

/// Every hash that each function has in these files.
fn definitions<'a>(
    inputs: impl Iterator<Item = &'a Input>,
) -> HashMap<&'a ItemId, BTreeSet<&'a ItemHash>> {
    let mut definitions = HashMap::<_, BTreeSet<_>>::new();
    for input in inputs {
        let Input::Rust(source) = input else { continue };
        for function in source.items.iter().flat_map(|items| &items.functions) {
            let hashes = definitions.entry(&function.item.id).or_default();
            hashes.insert(&function.item.hash);
        }
    }
    definitions
}

/// How far an uncertain change can reach.
enum Bound<'a> {
    /// The tests that recorded this function.
    Recorded(&'a ItemId),
    /// Code that no hit names.
    Package(Cause),
}

/// The one place that decides this. A new uncertainty does not compile until it has a bound.
// @mara implements ADR-CHANGE-EFFECTS
// @mara implements REQ-UNCERTAIN-CHANGES
fn reach(uncertainty: &Uncertainty) -> Bound<'_> {
    Bound::Package(match uncertainty {
        Uncertainty::MacroScope(item)
        | Uncertainty::Position {
            item: Some(item),
            evidence: _,
        } => return Bound::Recorded(item),
        Uncertainty::Unparsed => Cause::Unparsed,
        Uncertainty::OutsideFunctions => Cause::OutsideFunctions,
        Uncertainty::AddedFunction(_) => Cause::AddedFunction,
        Uncertainty::Resolution(_) => Cause::Resolution,
        Uncertainty::Reach(_, Reach::CompileTime) => Cause::CompileTime,
        Uncertainty::Reach(_, Reach::AttributeMacro) => Cause::AttributeMacro,
        Uncertainty::Reach(_, Reach::LocalDeclaration) => Cause::LocalDeclaration,
        Uncertainty::Position {
            item: None,
            evidence: _,
        } => Cause::Position,
    })
}

/// The second step for one eligible test: every reason that applies.
// @mara implements ADR-CHANGE-EFFECTS
// @mara implements REQ-TEST-SCOPE
fn reasons<'a>(
    test: &TestId,
    baseline: &'a Baseline,
    paths: &BTreeMap<&'a SourcePath, PathEffect<'a>>,
    differing: &Differing<'a>,
    rules: &[RuleMatch],
) -> Vec<Reason<'a>> {
    let coverage = baseline.tests.get(test).map(|evidence| &evidence.coverage);
    let mut reasons = Vec::new();

    let mut items = BTreeMap::<_, BTreeSet<_>>::new();
    for item in differing.get(test).into_iter().flatten() {
        items.entry(&item.source).or_default().insert(*item);
    }
    let items = items.into_iter();
    reasons.extend(items.map(|(path, items)| Reason::ChangedItem { path, items }));

    let hits = coverage.and_then(TestCoverage::known);
    let files = hits.into_iter().flat_map(|hits| &hits.files);
    let differs = |change: &PathEffect| change.effect != Effect::Harmless;
    let changed = files.filter(|path| paths.get(path).is_some_and(differs));
    reasons.extend(changed.map(|path| Reason::ChangedFile { path }));

    for (path, change) in paths {
        // An unbounded change never gets here.
        let Effect::Packages { causes, packages } = &change.effect else {
            continue;
        };
        // Another package can compile the file or run a program built from it.
        let covers = !change.only_scripts && change.covering.contains(test);
        let mut programs = hits.into_iter().flat_map(|hits| &hits.programs);
        let covers = covers
            || change.relinked && programs.any(|program| packages.contains(program.parts().1));
        if packages.contains(&test.binary.package) || covers {
            let causes = causes.iter();
            reasons.extend(causes.map(|cause| Reason::UncertainChange {
                path,
                cause: *cause,
            }));
        }
    }

    let matching = rules.iter().enumerate();
    let matching = matching.filter(|(_, rule)| rule.tests.contains(test));
    reasons.extend(matching.map(|(matched, _)| Reason::PathRule { matched }));

    match coverage {
        None => reasons.push(Reason::NewTest),
        Some(coverage) => {
            let gaps = coverage.gaps();
            reasons.extend(gaps.map(|gaps| Reason::CoverageGap { gaps }));
        }
    }
    reasons
}

impl InputChange {
    /// `None` for a path that is no Rust file.
    fn rust(&self) -> Option<&SourceChanges> {
        match self {
            Self::Added(rust) | Self::Removed(rust) | Self::Modified(rust) => rust.as_ref(),
        }
    }
}
