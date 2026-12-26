//! The rows of format version 4. Any change to them needs a new
//! [`FORMAT_VERSION`](crate::baseline::FORMAT_VERSION).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, ErrorCode, Row, Transaction, params};

use crate::PackageName;
use crate::baseline::{
    Baseline, BuildScripts, Context, Gap, Gaps, Header, Hits, Identity, Link, Refresh, Revision,
    TestCoverage, TestEvidence, Value,
};
use crate::build::ArtifactId;
use crate::items::rust::{Function, Positions, Reach, RustItems, RustSource};
use crate::items::workspace::Input;
use crate::items::{ItemHash, ItemId, SourceItem, SourcePath};
use crate::nextest::{TestBinaryId, TestId};

/// Paths are bytes, since Linux does not require UTF-8.
///
/// - `input`: `outside` is set for Rust that parsed, `parse_error` for Rust that did not, and
///   neither for any other file.
/// - `script`: a path that the build scripts of a package read. `unlisted` holds such a file if it is
///   no input, and each directory that a script names.
/// - `compiled`: one package that compiles a file, by its directory. The file is no Rust file, a
///   symbolic link, or a Rust file that another package than the nearest one compiles. `link` holds the target of each such link and
///   whether Rust lies behind it.
/// - `item`: one definition that a test ran. The hash is null if no definition is known.
const SCHEMA: &str = "
CREATE TABLE snapshot (
    identity TEXT NOT NULL, path_base BLOB NOT NULL, refreshed_at INTEGER NOT NULL, revision TEXT
) STRICT;
CREATE TABLE context (name TEXT PRIMARY KEY, text TEXT, digest BLOB) STRICT, WITHOUT ROWID;
CREATE TABLE input (
    id INTEGER PRIMARY KEY, path BLOB NOT NULL, content BLOB NOT NULL, parse_error TEXT,
    outside BLOB, explicit_positions BLOB, opaque_positions BLOB
) STRICT;
CREATE TABLE function (
    input INTEGER NOT NULL, position INTEGER NOT NULL, name TEXT NOT NULL, hash BLOB NOT NULL,
    start_byte INTEGER NOT NULL, end_byte INTEGER NOT NULL, reach INTEGER NOT NULL,
    explicit_positions BLOB, opaque_positions BLOB, macro_scope INTEGER,
    context BLOB NOT NULL, resolution BLOB NOT NULL,
    PRIMARY KEY (input, position)
) STRICT, WITHOUT ROWID;
CREATE TABLE script (
    package BLOB NOT NULL, kind TEXT NOT NULL, path BLOB NOT NULL,
    PRIMARY KEY (package, kind, path)
) STRICT, WITHOUT ROWID;
CREATE TABLE unlisted (path BLOB PRIMARY KEY, content BLOB NOT NULL) STRICT, WITHOUT ROWID;
CREATE TABLE compiled (
    path BLOB NOT NULL, package BLOB NOT NULL, PRIMARY KEY (path, package)
) STRICT, WITHOUT ROWID;
CREATE TABLE link (
    path BLOB PRIMARY KEY, target BLOB NOT NULL, leads_to_rust INTEGER NOT NULL
) STRICT, WITHOUT ROWID;
CREATE TABLE test (
    id INTEGER PRIMARY KEY, package TEXT NOT NULL, binary TEXT NOT NULL, name TEXT NOT NULL,
    coverage TEXT NOT NULL, origin TEXT
) STRICT;
CREATE TABLE gap (
    test INTEGER NOT NULL, code TEXT NOT NULL, PRIMARY KEY (test, code)
) STRICT, WITHOUT ROWID;
CREATE TABLE item (
    id INTEGER PRIMARY KEY, source BLOB NOT NULL, name TEXT NOT NULL, hash BLOB
) STRICT;
CREATE TABLE item_hit (
    test INTEGER NOT NULL, item INTEGER NOT NULL, PRIMARY KEY (test, item)
) STRICT, WITHOUT ROWID;
CREATE TABLE program (
    id INTEGER PRIMARY KEY, kind TEXT NOT NULL, package TEXT NOT NULL, name TEXT NOT NULL
) STRICT;
CREATE TABLE program_hit (
    test INTEGER NOT NULL, program INTEGER NOT NULL, PRIMARY KEY (test, program)
) STRICT, WITHOUT ROWID;
CREATE TABLE file_hit (
    test INTEGER NOT NULL, path BLOB NOT NULL, PRIMARY KEY (test, path)
) STRICT, WITHOUT ROWID;
";

/// Why the rows could not be written or read.
pub(super) enum Fault {
    /// The content is wrong.
    Damage(String),
    /// SQLite could not get at the content, which can be sound.
    Access(rusqlite::Error),
}

impl From<rusqlite::Error> for Fault {
    fn from(error: rusqlite::Error) -> Self {
        match error.sqlite_error_code() {
            // Without a code, a value has the wrong type or a row is missing. `Unknown` stands
            // for a missing table or column.
            None
            | Some(
                ErrorCode::Unknown
                | ErrorCode::DatabaseCorrupt
                | ErrorCode::NotADatabase
                | ErrorCode::ConstraintViolation
                | ErrorCode::TypeMismatch
                | ErrorCode::TooBig,
            ) => Self::Damage(error.to_string()),
            Some(_) => Self::Access(error),
        }
    }
}

type Result<T> = std::result::Result<T, Fault>;

const GAPS: [Gap; 5] = [
    Gap::NoProfile,
    Gap::UnusableProfile,
    Gap::LostHits,
    Gap::UnresolvedSource,
    Gap::OutsideRoot,
];

const REACHES: [Reach; 3] = [
    Reach::CompileTime,
    Reach::AttributeMacro,
    Reach::LocalDeclaration,
];

fn reach_bit(reach: Reach) -> i64 {
    match reach {
        Reach::CompileTime => 1,
        Reach::AttributeMacro => 2,
        Reach::LocalDeclaration => 4,
    }
}

pub(super) fn write(
    connection: &mut Connection,
    baseline: &Baseline,
    identity: Identity,
) -> Result<()> {
    let transaction = connection.transaction()?;
    transaction.execute_batch(SCHEMA)?;
    transaction.execute(
        "INSERT INTO snapshot VALUES (?1, ?2, ?3, ?4)",
        params![
            identity.to_string(),
            path_bytes(&baseline.path_base),
            baseline.refresh.at,
            baseline.refresh.revision.as_ref().map(Revision::as_str),
        ],
    )?;
    let mut context = transaction.prepare("INSERT INTO context VALUES (?1, ?2, ?3)")?;
    for (name, value) in &baseline.context.0 {
        let (text, digest) = match value {
            Value::Text(text) => (Some(text), None),
            Value::Digest(digest) => (None, Some(digest)),
        };
        context.execute(params![name.to_string(), text, digest])?;
    }
    drop(context);
    write_inputs(&transaction, &baseline.inputs)?;
    write_scripts(&transaction, &baseline.scripts)?;
    let mut compiled = transaction.prepare("INSERT INTO compiled VALUES (?1, ?2)")?;
    for (path, packages) in &baseline.compiled {
        for package in packages {
            compiled.execute(params![path_bytes(path.as_path()), path_bytes(package)])?;
        }
    }
    drop(compiled);
    let mut link = transaction.prepare("INSERT INTO link VALUES (?1, ?2, ?3)")?;
    for (path, found) in &baseline.links {
        link.execute(params![
            path_bytes(path.as_path()),
            path_bytes(&found.target),
            found.leads_to_rust,
        ])?;
    }
    drop(link);
    write_tests(&transaction, &baseline.tests)?;
    Ok(transaction.commit()?)
}

fn write_inputs(transaction: &Transaction, inputs: &BTreeMap<SourcePath, Input>) -> Result<()> {
    let mut insert =
        transaction.prepare("INSERT INTO input VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)")?;
    let mut insert_function = transaction.prepare(
        "INSERT INTO function VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
    )?;
    for (id, (path, input)) in inputs.iter().enumerate() {
        let (content, items, parse_error) = match input {
            Input::Other(content) => (content, None, None),
            Input::Rust(source) => (
                &source.content,
                source.items.as_ref().ok(),
                source.items.as_ref().err(),
            ),
        };
        let positions = items.map(|items| &items.outside_positions);
        insert.execute(params![
            id,
            path_bytes(path.as_path()),
            content.as_bytes(),
            parse_error,
            items.map(|items| items.outside.as_bytes()),
            positions.and_then(|positions| positions.explicit.as_ref()),
            positions.and_then(|positions| positions.opaque.as_ref()),
        ])?;
        let functions = items.into_iter().flat_map(|items| &items.functions);
        for (position, function) in functions.enumerate() {
            let range = function.item.byte_range();
            let reach: i64 = function.reach.iter().copied().map(reach_bit).sum();
            insert_function.execute(params![
                id,
                position,
                function.item.id.qualified_name,
                function.item.hash.as_bytes(),
                range.start,
                range.end,
                reach,
                function.positions.explicit,
                function.positions.opaque,
                function.macro_scope,
                function.context.as_bytes(),
                function.resolution.as_bytes(),
            ])?;
        }
    }
    Ok(())
}

fn write_scripts(transaction: &Transaction, scripts: &BuildScripts) -> Result<()> {
    let mut insert = transaction.prepare("INSERT INTO script VALUES (?1, ?2, ?3)")?;
    for (package, kind, path) in scripts.rows() {
        insert.execute(params![path_bytes(package), kind, path_bytes(path)])?;
    }
    let mut insert = transaction.prepare("INSERT INTO unlisted VALUES (?1, ?2)")?;
    for (path, content) in &scripts.unlisted {
        insert.execute(params![path_bytes(path.as_path()), content.as_bytes()])?;
    }
    Ok(())
}

fn write_tests(transaction: &Transaction, tests: &BTreeMap<TestId, TestEvidence>) -> Result<()> {
    let mut insert = transaction.prepare("INSERT INTO test VALUES (?1, ?2, ?3, ?4, ?5, ?6)")?;
    let mut insert_gap = transaction.prepare("INSERT INTO gap VALUES (?1, ?2)")?;
    let mut insert_item = transaction.prepare("INSERT INTO item VALUES (?1, ?2, ?3, ?4)")?;
    let mut hit_item = transaction.prepare("INSERT INTO item_hit VALUES (?1, ?2)")?;
    let mut insert_program = transaction.prepare("INSERT INTO program VALUES (?1, ?2, ?3, ?4)")?;
    let mut hit_program = transaction.prepare("INSERT INTO program_hit VALUES (?1, ?2)")?;
    let mut hit_file = transaction.prepare("INSERT INTO file_hit VALUES (?1, ?2)")?;
    // Many tests run the same code, so each definition and program is stored once.
    let mut items: HashMap<(&ItemId, Option<&ItemHash>), usize> = HashMap::new();
    let mut programs: HashMap<&ArtifactId, usize> = HashMap::new();

    let no_hits = Hits::default();
    for (test, (id, evidence)) in tests.iter().enumerate() {
        let (coverage, hits, gaps) = match &evidence.coverage {
            TestCoverage::Complete(hits) => ("complete", hits, None),
            TestCoverage::Incomplete { known, gaps } => ("incomplete", known, Some(gaps)),
            TestCoverage::Missing { gaps } => ("missing", &no_hits, Some(gaps)),
        };
        insert.execute(params![
            test,
            id.binary.package.0,
            id.binary.nextest_id,
            id.name,
            coverage,
            evidence.origin.as_ref().map(Revision::as_str),
        ])?;
        for gap in gaps.into_iter().flat_map(Gaps::as_set) {
            insert_gap.execute(params![test, gap.code()])?;
        }
        for (item, hashes) in &hits.items {
            let unknown = hashes.is_empty().then_some(None);
            for hash in hashes.iter().map(Some).chain(unknown) {
                let next = items.len();
                let row = *items.entry((item, hash)).or_insert(next);
                if row == next {
                    insert_item.execute(params![
                        row,
                        path_bytes(item.source.as_path()),
                        item.qualified_name,
                        hash.map(ItemHash::as_bytes),
                    ])?;
                }
                hit_item.execute(params![test, row])?;
            }
        }
        for program in &hits.programs {
            let next = programs.len();
            let row = *programs.entry(program).or_insert(next);
            if row == next {
                let (kind, package, name) = program.parts();
                insert_program.execute(params![row, kind, package.0, name])?;
            }
            hit_program.execute(params![test, row])?;
        }
        for file in &hits.files {
            hit_file.execute(params![test, path_bytes(file.as_path())])?;
        }
    }
    Ok(())
}

pub(super) fn identity(connection: &Connection) -> Result<Identity> {
    let text: String =
        connection.query_row("SELECT identity FROM snapshot", [], |row| row.get(0))?;
    Identity::from_hex(&text).ok_or_else(|| Fault::Damage(format!("{text:?} is no identity")))
}

pub(super) fn header(connection: &Connection) -> Result<Header> {
    let (path_base, refresh) = snapshot(connection)?;
    let mut origins = BTreeSet::new();
    each(connection, "SELECT DISTINCT origin FROM test", |row| {
        origins.extend(revision(row.get(0)?)?);
        Ok(())
    })?;
    let mut lost: BTreeMap<_, BTreeSet<_>> = BTreeMap::new();
    let with_gaps =
        "SELECT package, binary, name, code FROM test LEFT JOIN gap ON gap.test = test.id
                     WHERE coverage <> 'complete'";
    each(connection, with_gaps, |row| {
        let codes = lost.entry(test_id(row, 0)?).or_default();
        if let Some(code) = row.get(3)? {
            codes.insert(gap(code)?);
        }
        Ok(())
    })?;
    let mut gaps = BTreeMap::new();
    for (test, codes) in lost {
        gaps.insert(test, some_gap(codes)?);
    }
    Ok(Header {
        identity: identity(connection)?,
        path_base,
        context: context(connection)?,
        refresh,
        origins,
        gaps,
        programs: programs(connection)?.into_values().collect(),
    })
}

/// Read every row. The caller compares the identity.
pub(super) fn baseline(connection: &Connection) -> Result<Baseline> {
    let (path_base, refresh) = snapshot(connection)?;
    Ok(Baseline {
        path_base,
        context: context(connection)?,
        refresh,
        inputs: inputs(connection)?,
        scripts: scripts(connection)?,
        compiled: compiled(connection)?,
        links: links(connection)?,
        tests: tests(connection)?,
    })
}

fn snapshot(connection: &Connection) -> Result<(PathBuf, Refresh)> {
    let query = "SELECT path_base, refreshed_at, revision FROM snapshot";
    let (path_base, at, id): (Vec<u8>, _, _) =
        connection.query_row(query, [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
    let refresh = Refresh {
        at,
        revision: revision(id)?,
    };
    Ok((OsStr::from_bytes(&path_base).into(), refresh))
}

fn context(connection: &Connection) -> Result<Context> {
    let mut context = Context::default();
    each(
        connection,
        "SELECT name, text, digest FROM context",
        |row| {
            let name: String = row.get(0)?;
            let value = match (row.get(1)?, row.get(2)?) {
                (Some(text), None) => Value::Text(text),
                (None, Some(digest)) => Value::Digest(digest),
                _ => return Err(Fault::Damage(format!("the input {name} needs one value"))),
            };
            let name = name
                .parse()
                .map_err(|_| Fault::Damage(format!("{name:?} is no context input")))?;
            context.0.insert(name, value);
            Ok(())
        },
    )?;
    Ok(context)
}

fn inputs(connection: &Connection) -> Result<BTreeMap<SourcePath, Input>> {
    let mut functions: HashMap<i64, Vec<StoredFunction>> = HashMap::new();
    let query = "SELECT input, name, hash, start_byte, end_byte, reach, explicit_positions,
                        opaque_positions, macro_scope, context, resolution
                 FROM function ORDER BY input, position";
    each(connection, query, |row| {
        let reach: i64 = row.get(5)?;
        let function = StoredFunction {
            name: row.get(1)?,
            hash: hash(row.get(2)?)?,
            start: row.get(3)?,
            end: row.get(4)?,
            reach: REACHES
                .into_iter()
                .filter(|kind| reach & reach_bit(*kind) != 0)
                .collect(),
            positions: positions(row, 6)?,
            macro_scope: row.get(8)?,
            context: hash(row.get(9)?)?,
            resolution: hash(row.get(10)?)?,
        };
        functions.entry(row.get(0)?).or_default().push(function);
        Ok(())
    })?;

    let mut inputs = BTreeMap::new();
    let query = "SELECT id, path, content, parse_error, outside, explicit_positions,
                        opaque_positions
                 FROM input";
    each(connection, query, |row| {
        let path = source_path(row.get(1)?)?;
        let content = hash(row.get(2)?)?;
        let outside: Option<Vec<u8>> = row.get(4)?;
        let items = match (row.get::<_, Option<String>>(3)?, outside) {
            (None, None) => {
                inputs.insert(path, Input::Other(content));
                return Ok(());
            }
            (Some(error), _) => Err(error),
            (None, Some(outside)) => {
                let functions = functions.remove(&row.get(0)?).unwrap_or_default();
                Ok(RustItems {
                    functions: functions
                        .into_iter()
                        .map(|function| function.of(&path))
                        .collect::<Result<_>>()?,
                    outside: hash(outside)?,
                    outside_positions: positions(row, 5)?,
                })
            }
        };
        let source = RustSource {
            path: path.clone(),
            content,
            items,
        };
        inputs.insert(path, Input::Rust(source));
        Ok(())
    })?;
    Ok(inputs)
}

fn scripts(connection: &Connection) -> Result<BuildScripts> {
    let mut scripts = BuildScripts::default();
    let path = |bytes: Vec<u8>| PathBuf::from(OsStr::from_bytes(&bytes));
    each(
        connection,
        "SELECT package, kind, path FROM script",
        |row| {
            let kind: String = row.get(1)?;
            let added = scripts.add_row(path(row.get(0)?), &kind, path(row.get(2)?));
            added.ok_or_else(|| Fault::Damage(format!("{kind:?} is no kind of script input")))
        },
    )?;
    each(connection, "SELECT path, content FROM unlisted", |row| {
        let (path, content) = (source_path(row.get(0)?)?, hash(row.get(1)?)?);
        scripts.unlisted.insert(path, content);
        Ok(())
    })?;
    Ok(scripts)
}

fn compiled(connection: &Connection) -> Result<BTreeMap<SourcePath, BTreeSet<PathBuf>>> {
    let mut compiled = BTreeMap::<_, BTreeSet<_>>::new();
    each(connection, "SELECT path, package FROM compiled", |row| {
        let package: Vec<u8> = row.get(1)?;
        let packages = compiled.entry(source_path(row.get(0)?)?).or_default();
        packages.insert(OsStr::from_bytes(&package).into());
        Ok(())
    })?;
    Ok(compiled)
}

fn links(connection: &Connection) -> Result<BTreeMap<SourcePath, Link>> {
    let mut links = BTreeMap::new();
    each(connection, "SELECT * FROM link", |row| {
        let target: Vec<u8> = row.get(1)?;
        let link = Link {
            target: OsStr::from_bytes(&target).into(),
            leads_to_rust: row.get(2)?,
        };
        links.insert(source_path(row.get(0)?)?, link);
        Ok(())
    })?;
    Ok(links)
}

/// A function without the path that its file supplies.
struct StoredFunction {
    name: String,
    hash: ItemHash,
    start: usize,
    end: usize,
    reach: BTreeSet<Reach>,
    positions: Positions,
    macro_scope: Option<usize>,
    context: ItemHash,
    resolution: ItemHash,
}

impl StoredFunction {
    fn of(self, source: &SourcePath) -> Result<Function> {
        let id = ItemId {
            source: source.clone(),
            qualified_name: self.name,
        };
        let item = SourceItem::new(id, self.hash, self.start..self.end)
            .ok_or_else(|| Fault::Damage("a function has no source range".to_owned()))?;
        Ok(Function {
            item,
            reach: self.reach,
            positions: self.positions,
            macro_scope: self.macro_scope,
            context: self.context,
            resolution: self.resolution,
        })
    }
}

fn tests(connection: &Connection) -> Result<BTreeMap<TestId, TestEvidence>> {
    let mut gaps: HashMap<i64, BTreeSet<Gap>> = HashMap::new();
    each(connection, "SELECT test, code FROM gap", |row| {
        let gap = gap(row.get(1)?)?;
        gaps.entry(row.get(0)?).or_default().insert(gap);
        Ok(())
    })?;
    let mut hits = hits(connection)?;

    let mut tests = BTreeMap::new();
    let query = "SELECT package, binary, name, id, coverage, origin FROM test";
    each(connection, query, |row| {
        let id: i64 = row.get(3)?;
        let known = hits.remove(&id).unwrap_or_default();
        let gaps = gaps.remove(&id).unwrap_or_default();
        let coverage: String = row.get(4)?;
        let coverage = match coverage.as_str() {
            "complete" if !gaps.is_empty() => {
                return Err(Fault::Damage(
                    "a test with complete coverage has a gap".into(),
                ));
            }
            "missing" if known != Hits::default() => {
                return Err(Fault::Damage("a test without coverage has hits".into()));
            }
            "complete" => TestCoverage::Complete(known),
            "incomplete" => TestCoverage::Incomplete {
                known,
                gaps: some_gap(gaps)?,
            },
            "missing" => TestCoverage::Missing {
                gaps: some_gap(gaps)?,
            },
            _ => {
                return Err(Fault::Damage(format!(
                    "{coverage:?} is no kind of coverage"
                )));
            }
        };
        let evidence = TestEvidence {
            coverage,
            origin: revision(row.get(5)?)?,
        };
        tests.insert(test_id(row, 0)?, evidence);
        Ok(())
    })?;
    Ok(tests)
}

fn hits(connection: &Connection) -> Result<HashMap<i64, Hits>> {
    let mut items: HashMap<i64, (ItemId, Option<ItemHash>)> = HashMap::new();
    each(
        connection,
        "SELECT id, source, name, hash FROM item",
        |row| {
            let item = ItemId {
                source: source_path(row.get(1)?)?,
                qualified_name: row.get(2)?,
            };
            let digest: Option<Vec<u8>> = row.get(3)?;
            items.insert(row.get(0)?, (item, digest.map(hash).transpose()?));
            Ok(())
        },
    )?;
    let programs = programs(connection)?;
    let unknown = || Fault::Damage("a hit names an unknown row".to_owned());

    let mut hits: HashMap<i64, Hits> = HashMap::new();
    each(connection, "SELECT test, item FROM item_hit", |row| {
        let (item, hash) = items.get(&row.get(1)?).ok_or_else(unknown)?;
        let known = &mut hits.entry(row.get(0)?).or_default().items;
        known.entry(item.clone()).or_default().extend(hash.clone());
        Ok(())
    })?;
    each(connection, "SELECT test, program FROM program_hit", |row| {
        let program = programs.get(&row.get(1)?).ok_or_else(unknown)?;
        let known = hits.entry(row.get(0)?).or_default();
        known.programs.insert(program.clone());
        Ok(())
    })?;
    each(connection, "SELECT test, path FROM file_hit", |row| {
        let file = source_path(row.get(1)?)?;
        hits.entry(row.get(0)?).or_default().files.insert(file);
        Ok(())
    })?;
    Ok(hits)
}

fn programs(connection: &Connection) -> Result<HashMap<i64, ArtifactId>> {
    let mut programs = HashMap::new();
    each(
        connection,
        "SELECT id, kind, package, name FROM program",
        |row| {
            let kind: String = row.get(1)?;
            let package = PackageName(row.get(2)?);
            let target = row.get(3)?;
            let program = match kind.as_str() {
                "test" => ArtifactId::Test(TestBinaryId {
                    package,
                    nextest_id: target,
                }),
                "executable" => ArtifactId::Executable { package, target },
                "example" => ArtifactId::Example { package, target },
                _ => return Err(Fault::Damage(format!("{kind:?} is no kind of program"))),
            };
            programs.insert(row.get(0)?, program);
            Ok(())
        },
    )?;
    Ok(programs)
}

fn each(
    connection: &Connection,
    query: &str,
    mut visit: impl FnMut(&Row) -> Result<()>,
) -> Result<()> {
    let mut statement = connection.prepare(query)?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        visit(row)?;
    }
    Ok(())
}

/// The package, binary, and name start at column `first`.
fn test_id(row: &Row, first: usize) -> Result<TestId> {
    Ok(TestId {
        binary: TestBinaryId {
            package: PackageName(row.get(first)?),
            nextest_id: row.get(first + 1)?,
        },
        name: row.get(first + 2)?,
    })
}

/// The explicit and opaque digests start at column `first`.
fn positions(row: &Row, first: usize) -> Result<Positions> {
    Ok(Positions {
        explicit: row.get(first)?,
        opaque: row.get(first + 1)?,
    })
}

fn revision(id: Option<String>) -> Result<Option<Revision>> {
    id.map(|id| Revision::new(&id).ok_or_else(|| Fault::Damage(format!("{id:?} is no revision"))))
        .transpose()
}

fn gap(code: String) -> Result<Gap> {
    GAPS.into_iter()
        .find(|gap| gap.code() == code)
        .ok_or_else(|| Fault::Damage(format!("{code:?} is no gap")))
}

fn some_gap(gaps: BTreeSet<Gap>) -> Result<Gaps> {
    Gaps::new(gaps)
        .ok_or_else(|| Fault::Damage("a test without complete coverage has no gap".to_owned()))
}

fn hash(bytes: Vec<u8>) -> Result<ItemHash> {
    ItemHash::new(bytes).ok_or_else(|| Fault::Damage("a digest is empty".to_owned()))
}

fn path_bytes(path: &Path) -> &[u8] {
    path.as_os_str().as_bytes()
}

fn source_path(bytes: Vec<u8>) -> Result<SourcePath> {
    let path = Path::new(OsStr::from_bytes(&bytes));
    SourcePath::new(path)
        .filter(|kept| kept.as_path().as_os_str() == path.as_os_str())
        .ok_or_else(|| Fault::Damage(format!("{path:?} is no path below the root")))
}
