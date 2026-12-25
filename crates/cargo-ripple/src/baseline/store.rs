//! One SQLite file for each baseline. A published file never changes. A new one replaces it.

mod tables;

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::{self, File, Permissions};
use std::io::{self, ErrorKind, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{self, Component, Path, PathBuf};

use rusqlite::{Connection, ErrorCode, OpenFlags};
use tempfile::NamedTempFile;

use super::{Baseline, FORMAT_VERSION, Header, Identity};
use tables::Fault;

/// Where the baseline lives below the Cargo workspace.
pub const DEFAULT_PATH: &str = "target/ripple/baseline.sqlite";

/// `rppl` in the file header tells a baseline from another program's database.
const APPLICATION_ID: i32 = i32::from_be_bytes(*b"rppl");

/// What follows the name of a baseline in the names of the files that belong to it: the lock, the
/// two journals of SQLite, and the shared memory of the first journal.
const SIDE_FILES: [&str; 4] = [LOCK, JOURNALS[0], JOURNALS[1], "-shm"];
const LOCK: &str = ".lock";
/// Either can hold changes that the database lacks.
const JOURNALS: [&str; 2] = ["-wal", "-journal"];
/// How many random letters and digits end the name of a temporary file. A name that a user picks
/// is unlikely to have this form.
const RANDOM_LENGTH: usize = 16;

#[derive(Debug)]
pub enum StoreError {
    Io {
        path: PathBuf,
        source: io::Error,
    },
    /// Another program wrote this file.
    NotABaseline(PathBuf),
    /// Another Ripple wrote this file.
    Version {
        path: PathBuf,
        found: i32,
    },
    Damaged {
        path: PathBuf,
        reason: String,
    },
    /// Another program left changes beside the baseline that the file itself does not show.
    Unsettled {
        path: PathBuf,
        beside: PathBuf,
    },
    /// The new baseline could not be stored.
    Write {
        path: PathBuf,
        reason: String,
    },
    /// The caller withdrew before anything was written.
    Cancelled(io::Error),
    /// Another writer published after this one started. `None` stands for no baseline.
    Stale {
        path: PathBuf,
        started_from: Option<Identity>,
        current: Option<Identity>,
    },
}

/// Read what `status` reports without loading the coverage. `None` when no file exists.
// @mara implements REQ-FORMAT-VERSIONS
pub fn read_header(path: &Path) -> Result<Option<Header>, StoreError> {
    let Some(connection) = open(path)? else {
        return Ok(None);
    };
    let header = tables::header(&connection).map_err(unreadable(path))?;
    // A journal that appeared during the read means the rows can be out of date.
    refuse_unsettled(path)?;
    Ok(Some(header))
}

/// Load a whole baseline and check it against its identity. `None` when no file exists.
// @mara implements ADR-EVIDENCE-IDENTITY
pub fn load(path: &Path) -> Result<Option<Baseline>, StoreError> {
    let Some(connection) = open(path)? else {
        return Ok(None);
    };
    let checked = || {
        let stored = tables::header(&connection)?;
        let baseline = tables::baseline(&connection)?;
        let computed = baseline.header();
        if computed.identity != stored.identity {
            Err(Fault::Damage(format!(
                "it names the identity {}, but its content has {}",
                stored.identity, computed.identity
            )))
        } else if computed != stored {
            Err(Fault::Damage(
                "its header does not match its content".to_owned(),
            ))
        } else {
            Ok(baseline)
        }
    };
    let baseline = checked().map_err(unreadable(path))?;
    refuse_unsettled(path)?;
    Ok(Some(baseline))
}

/// Replace the baseline at `path` if it still has the identity that the writer started from.
/// Pass `None` if there was no baseline. Any error leaves the previous file as it was.
// @mara implements REQ-PUBLISH-BASELINE
// @mara implements ADR-PUBLISH-RENAME
pub fn publish(
    path: &Path,
    baseline: &Baseline,
    started_from: Option<Identity>,
) -> Result<Identity, StoreError> {
    publish_unless(path, baseline, started_from, || Ok(()))
}

/// The same, unless `check` fails. It runs once this writer has the lock and has written nothing.
// @mara implements ADR-INTERRUPTION
pub(crate) fn publish_unless(
    path: &Path,
    baseline: &Baseline,
    started_from: Option<Identity>,
    check: impl FnOnce() -> io::Result<()>,
) -> Result<Identity, StoreError> {
    let mut path = resolve(path)?;
    // A new directory can complete a path that leads to another link.
    for _ in 0..MAX_LINKS {
        fs::create_dir_all(directory_of(&path)).map_err(io_error(&path))?;
        let target = resolve(&path)?;
        if target == path {
            break;
        }
        path = target;
    }
    let (path, directory) = (&path, directory_of(&path));
    let Some(name) = path.file_name() else {
        return Err(io_error(path)(ErrorKind::IsADirectory.into()));
    };

    // Closing the file releases the lock, so it must live until the rename.
    let _lock = lock(&beside(path, LOCK))?;
    check().map_err(StoreError::Cancelled)?;
    // The stored identity alone does not show that the evidence is intact.
    let current = load(path)?.map(|baseline| baseline.identity());
    if current != started_from {
        return Err(StoreError::Stale {
            path: path.clone(),
            started_from,
            current,
        });
    }

    let prefix = joined(&[OsStr::new("."), name, OsStr::new(".partial-")]);
    // Every writer takes the lock before it creates its file and holds it until the rename, so the
    // files that exist now belong to writers that are gone.
    remove_abandoned(directory, &prefix);
    let partial = tempfile::Builder::new()
        .prefix(&prefix)
        .rand_bytes(RANDOM_LENGTH)
        // The default allows only the owner to read it. This leaves the choice to the umask.
        .permissions(Permissions::from_mode(0o666))
        .tempfile_in(directory)
        .map_err(io_error(directory))?;
    let identity = baseline.identity();
    write(&partial, baseline, identity).map_err(|fault| StoreError::Write {
        path: path.clone(),
        reason: match fault {
            Fault::Damage(reason) => reason,
            Fault::Access(error) => error.to_string(),
        },
    })?;
    // Without this, a power loss after the rename could leave an empty file.
    partial.as_file().sync_all().map_err(io_error(path))?;
    // Another program can have written a journal since the load. It would apply to the new file.
    refuse_unsettled(path)?;
    partial
        .persist(path)
        .map_err(|error| io_error(path)(error.error))?;
    Ok(identity)
}

/// Remove the temporary files that killed writers of this baseline left. Only the writer that holds
/// the lock may call this. A failure costs disk space only, so it is a warning.
// @mara implements ADR-PUBLISH-RENAME
fn remove_abandoned(directory: &Path, prefix: &OsStr) {
    let warn = |path: &Path, error: io::Error| {
        // `eprintln!` would panic if standard error is closed.
        let _ = writeln!(
            io::stderr(),
            "cargo-ripple: cannot remove what an interrupted collection left at {}: {error}",
            path.display()
        );
    };
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) => return warn(directory, error),
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => return warn(directory, error),
        };
        let name = entry.file_name();
        let random = name.as_bytes().strip_prefix(prefix.as_bytes());
        if !random.is_some_and(|random| {
            random.len() == RANDOM_LENGTH && random.iter().all(u8::is_ascii_alphanumeric)
        }) {
            continue;
        }
        let path = entry.path();
        let removed = entry.file_type().and_then(|kind| {
            if kind.is_file() && is_partial(&path)? {
                fs::remove_file(&path)?;
            }
            Ok(())
        });
        match removed {
            Err(error) if error.kind() != ErrorKind::NotFound => warn(&path, error),
            _ => {}
        }
    }
}

/// Whether a killed writer can have left this content. SQLite writes the application ID with the
/// first page, so the file has it or is still empty.
fn is_partial(path: &Path) -> io::Result<bool> {
    // The offset that SQLite's file format gives the application ID.
    const ID: usize = 68;
    let mut start = Vec::new();
    File::open(path)?
        .take(ID as u64 + 4)
        .read_to_end(&mut start)?;
    Ok(start.is_empty()
        || start.starts_with(b"SQLite format 3\0")
            && start.get(ID..) == Some(&APPLICATION_ID.to_be_bytes()[..]))
}

/// Whether a file that another program writes at `other` would change the baseline at `path` or a
/// file that belongs to it. None of them needs to exist yet.
pub(crate) fn overwrites(other: &Path, path: &Path) -> Result<bool, StoreError> {
    let other = destination(other)?;
    let path = destination(path)?;
    let mut own = vec![path.clone()];
    for suffix in SIDE_FILES {
        own.push(destination(&beside(&path, suffix))?);
    }
    for own in own {
        if own == other || is_same_file(&own, &other)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether both names lead to one existing file, as hard links do.
fn is_same_file(one: &Path, other: &Path) -> Result<bool, StoreError> {
    let number = |path: &Path| match fs::metadata(path) {
        Ok(metadata) => Ok(Some((metadata.dev(), metadata.ino()))),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(io_error(path)(error)),
    };
    let one = number(one)?;
    Ok(one.is_some() && one == number(other)?)
}

/// The file that a program would write at this path after it creates the directories above it.
fn destination(path: &Path) -> Result<PathBuf, StoreError> {
    let target = resolve(&path::absolute(path).map_err(io_error(path))?)?;
    let mut found = PathBuf::new();
    for part in target.components() {
        match part {
            // `found` has no link in it, so its parent is the directory above it.
            Component::ParentDir => {
                found.pop();
            }
            part => found = resolve(&found.join(part))?,
        }
    }
    Ok(found)
}

/// The file whose name continues that of the baseline.
fn beside(path: &Path, suffix: &str) -> PathBuf {
    joined(&[path.as_os_str(), OsStr::new(suffix)]).into()
}

/// How many times a new directory may reveal another link before publication goes ahead.
const MAX_LINKS: usize = 8;

fn directory_of(path: &Path) -> &Path {
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    }
}

fn write(file: &NamedTempFile, baseline: &Baseline, identity: Identity) -> Result<(), Fault> {
    let mut connection = Connection::open(file.path())?;
    // A failed write discards the whole file, so nothing needs a journal.
    connection.pragma_update(None, "journal_mode", "OFF")?;
    connection.pragma_update(None, "synchronous", "OFF")?;
    connection.pragma_update(None, "application_id", APPLICATION_ID)?;
    connection.pragma_update(None, "user_version", FORMAT_VERSION)?;
    tables::write(&mut connection, baseline, identity)?;
    connection.close().map_err(|(_, error)| error)?;
    // Never replace a good baseline with one that no reader accepts.
    match load(file.path()) {
        Ok(_) => Ok(()),
        Err(StoreError::Damaged { reason, .. }) => Err(Fault::Damage(reason)),
        Err(error) => Err(Fault::Damage(error.to_string())),
    }
}

/// Wait for every other writer to finish.
fn lock(path: &Path) -> Result<File, StoreError> {
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
        .map_err(io_error(path))?;
    file.lock().map_err(io_error(path))?;
    Ok(file)
}

/// Follow symbolic links to the file they name, even if it does not exist yet. A rename over a link
/// would replace the link, and SQLite looks for its journals beside the target.
fn resolve(path: &Path) -> Result<PathBuf, StoreError> {
    let mut target = path.to_path_buf();
    loop {
        match fs::canonicalize(&target) {
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            // This also ends a circle of links.
            resolved => return resolved.map_err(io_error(path)),
        }
        match fs::read_link(&target) {
            Ok(next) => target = target.parent().unwrap_or(Path::new("")).join(next),
            // Nothing is there, or something that is not a link has just appeared.
            Err(_) => return Ok(target),
        }
    }
}

/// Open a published file and check its format.
// @mara implements REQ-READ-ONLY
fn open(path: &Path) -> Result<Option<Connection>, StoreError> {
    // Check for journals beside the same file that SQLite opens, even if a link changes.
    let path = &resolve(path)?;
    refuse_unsettled(path)?;
    match fs::metadata(path) {
        Ok(metadata) if metadata.is_file() => {}
        Ok(_) => return Err(StoreError::NotABaseline(path.to_path_buf())),
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(io_error(path)(error)),
    }
    // SQLite does not say why it cannot open a file.
    File::open(path).map_err(io_error(path))?;

    let uri = immutable_uri(path).map_err(io_error(path))?;
    let opened = || {
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI;
        let connection = Connection::open_with_flags(uri, flags)?;
        // A large sort can otherwise use a temporary file.
        connection.pragma_update(None, "temp_store", "MEMORY")?;
        let number = |name| connection.pragma_query_value(None, name, |row| row.get::<_, i32>(0));
        let (application, version) = (number("application_id")?, number("user_version")?);
        Ok((connection, application, version))
    };
    let (connection, application, version) = opened().map_err(|error: rusqlite::Error| {
        if error.sqlite_error_code() == Some(ErrorCode::NotADatabase) {
            StoreError::NotABaseline(path.to_path_buf())
        } else {
            unreadable(path)(error.into())
        }
    })?;
    if application != APPLICATION_ID {
        return Err(StoreError::NotABaseline(path.to_path_buf()));
    }
    if u32::try_from(version) != Ok(FORMAT_VERSION) {
        return Err(StoreError::Version {
            path: path.to_path_buf(),
            found: version,
        });
    }
    Ok(Some(connection))
}

/// Refuse a file that another program changed through a write-ahead log or a rollback journal.
///
/// Such a file can hold a commit that the database lacks, or undo changes that the database shows.
/// SQLite has to write to settle them. It would also apply them to a new baseline at this path.
/// Ripple itself never leaves one. An empty file decides nothing.
fn refuse_unsettled(path: &Path) -> Result<(), StoreError> {
    let target = resolve(path)?;
    for suffix in JOURNALS {
        let beside = beside(&target, suffix);
        match fs::metadata(&beside) {
            Ok(metadata) if metadata.len() > 0 => {
                let path = path.to_path_buf();
                return Err(StoreError::Unsettled { path, beside });
            }
            // A name that is too long for this file is too long for SQLite's as well.
            Err(error)
                if !matches!(
                    error.kind(),
                    ErrorKind::NotFound | ErrorKind::InvalidFilename
                ) =>
            {
                return Err(io_error(&beside)(error));
            }
            _ => {}
        }
    }
    Ok(())
}

/// `immutable` stops SQLite from locking the file and from looking for a journal beside it.
fn immutable_uri(path: &Path) -> io::Result<String> {
    let mut uri = String::from("file://");
    for byte in path::absolute(path)?.as_os_str().as_bytes() {
        match byte {
            b'/' | b'.' | b'-' | b'_' | b'0'..=b'9' | b'A'..=b'Z' | b'a'..=b'z' => {
                uri.push(char::from(*byte));
            }
            _ => uri.push_str(&format!("%{byte:02X}")),
        }
    }
    uri.push_str("?immutable=1");
    Ok(uri)
}

fn joined(parts: &[&OsStr]) -> OsString {
    parts.iter().copied().collect()
}

fn io_error(path: &Path) -> impl FnOnce(io::Error) -> StoreError {
    let path = path.to_path_buf();
    move |source| StoreError::Io { path, source }
}

fn unreadable(path: &Path) -> impl FnOnce(Fault) -> StoreError {
    let path = path.to_path_buf();
    move |fault| match fault {
        Fault::Damage(reason) => StoreError::Damaged { path, reason },
        Fault::Access(error) => io_error(&path)(io::Error::other(error)),
    }
}

impl StoreError {
    /// What the caller can do next.
    pub(crate) fn recovery(&self) -> &'static str {
        match self {
            Self::Io { .. } => "Make the path accessible or name another one",
            Self::NotABaseline(_) => "Move it away or name another path",
            Self::Version { .. } => {
                "Use the Ripple that wrote it, or move it away and collect again"
            }
            Self::Damaged { .. } => "Copy it again, or move it away and collect again",
            Self::Unsettled { .. } => {
                "Close that program and try again. If the second file stays, move both away and \
                 collect again"
            }
            Self::Write { .. } => "Fix the cause and collect again",
            Self::Cancelled(_) => "Collect again",
            Self::Stale { .. } => "Collect again to build on the current file",
        }
    }

    /// What went wrong, without the recovery.
    pub(crate) fn reason(&self) -> String {
        let name = |identity: &Option<Identity>| match identity {
            Some(identity) => format!("baseline {identity}"),
            None => "no baseline".to_owned(),
        };
        match self {
            Self::Io { path, source } => format!("cannot access {}: {source}", path.display()),
            Self::NotABaseline(path) => format!("{} is not a Ripple baseline", path.display()),
            Self::Version { path, found } => format!(
                "the baseline at {} has format version {found}, but this Ripple reads version \
                 {FORMAT_VERSION}",
                path.display()
            ),
            Self::Damaged { path, reason } => {
                format!("the baseline at {} is damaged: {reason}", path.display())
            }
            Self::Unsettled { path, beside } => format!(
                "another program left changes to the baseline at {} in {}",
                path.display(),
                beside.display()
            ),
            Self::Write { path, reason } => format!(
                "cannot store the new baseline at {}: {reason}. Any previous baseline is unchanged",
                path.display()
            ),
            Self::Cancelled(error) => format!("the new baseline was not stored: {error}"),
            Self::Stale {
                path,
                started_from,
                current,
            } => format!(
                "{} changed during the collection. It started from {} and now finds {}. The \
                 current file is unchanged",
                path.display(),
                name(started_from),
                name(current)
            ),
        }
    }
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}. {}", self.reason(), self.recovery())
    }
}

impl std::error::Error for StoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } | Self::Cancelled(source) => Some(source),
            _ => None,
        }
    }
}
