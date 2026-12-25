//! One SQLite file for each baseline. A published file never changes. A new one replaces it.

mod tables;

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::{self, File, Permissions};
use std::io::{self, ErrorKind};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{self, Path, PathBuf};

use rusqlite::{Connection, ErrorCode, OpenFlags};
use tempfile::NamedTempFile;

use super::{Baseline, FORMAT_VERSION, Header, Identity};
use tables::Fault;

/// Where the baseline lives below the Cargo workspace.
pub const DEFAULT_PATH: &str = "target/ripple/baseline.sqlite";

/// `rppl` in the file header tells a baseline from another program's database.
const APPLICATION_ID: i32 = i32::from_be_bytes(*b"rppl");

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
    /// The new baseline could not be stored.
    Write {
        path: PathBuf,
        reason: String,
    },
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
    tables::header(&connection).map(Some).map_err(damaged(path))
}

/// Load a whole baseline and check it against its identity. `None` when no file exists.
// @mara implements ADR-EVIDENCE-IDENTITY
pub fn load(path: &Path) -> Result<Option<Baseline>, StoreError> {
    let Some(connection) = open(path)? else {
        return Ok(None);
    };
    let checked = || {
        let stored = tables::identity(&connection)?;
        let baseline = tables::baseline(&connection)?;
        let computed = baseline.identity();
        if computed == stored {
            Ok(baseline)
        } else {
            Err(Fault(format!(
                "it names the identity {stored}, but its content has {computed}"
            )))
        }
    };
    checked().map(Some).map_err(damaged(path))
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
    // A rename over a symbolic link would replace the link and leave its target behind.
    let path = &match fs::canonicalize(path) {
        Err(error) if error.kind() == ErrorKind::NotFound => path.to_path_buf(),
        resolved => resolved.map_err(io_error(path))?,
    };
    let Some(name) = path.file_name() else {
        return Err(io_error(path)(ErrorKind::IsADirectory.into()));
    };
    let directory = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    fs::create_dir_all(directory).map_err(io_error(directory))?;

    // Closing the file releases the lock, so it must live until the rename.
    let _lock = lock(&path.with_file_name(joined(&[name, OsStr::new(".lock")])))?;
    let current = match open(path)? {
        Some(connection) => Some(tables::identity(&connection).map_err(damaged(path))?),
        None => None,
    };
    if current != started_from {
        return Err(StoreError::Stale {
            path: path.clone(),
            started_from,
            current,
        });
    }

    let prefix = joined(&[OsStr::new("."), name, OsStr::new(".partial-")]);
    remove_leftovers(directory, &prefix);
    let partial = tempfile::Builder::new()
        .prefix(&prefix)
        // The default allows only the owner to read it. This leaves the choice to the umask.
        .permissions(Permissions::from_mode(0o666))
        .tempfile_in(directory)
        .map_err(io_error(directory))?;
    let identity = baseline.identity();
    write(&partial, baseline, identity).map_err(|Fault(reason)| StoreError::Write {
        path: path.clone(),
        reason,
    })?;
    // Without this, a power loss after the rename could leave an empty file.
    partial.as_file().sync_all().map_err(io_error(path))?;
    partial
        .persist(path)
        .map_err(|error| io_error(path)(error.error))?;
    Ok(identity)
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
        Err(StoreError::Damaged { reason, .. }) => Err(Fault(reason)),
        Err(error) => Err(Fault(error.to_string())),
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

/// Remove what interrupted writers left. Call this only under the lock. A file that stays does
/// no harm.
fn remove_leftovers(directory: &Path, prefix: &OsStr) {
    for entry in fs::read_dir(directory).into_iter().flatten().flatten() {
        if entry.file_name().as_bytes().starts_with(prefix.as_bytes()) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Open a published file and check its format.
// @mara implements REQ-READ-ONLY
fn open(path: &Path) -> Result<Option<Connection>, StoreError> {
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
            damaged(path)(error.into())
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

fn damaged(path: &Path) -> impl FnOnce(Fault) -> StoreError {
    let path = path.to_path_buf();
    move |Fault(reason)| StoreError::Damaged { path, reason }
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = |identity: &Option<Identity>| match identity {
            Some(identity) => format!("baseline {identity}"),
            None => "no baseline".to_owned(),
        };
        match self {
            Self::Io { path, source } => {
                write!(f, "cannot access {}: {source}", path.display())
            }
            Self::NotABaseline(path) => write!(
                f,
                "{} is not a Ripple baseline. Move it away or name another path",
                path.display()
            ),
            Self::Version { path, found } => write!(
                f,
                "the baseline at {} has format version {found}, but this Ripple reads version \
                 {FORMAT_VERSION}. Use the Ripple that wrote it, or move it away and collect again",
                path.display()
            ),
            Self::Damaged { path, reason } => write!(
                f,
                "the baseline at {} is damaged: {reason}. Copy it again, or move it away and \
                 collect again",
                path.display()
            ),
            Self::Write { path, reason } => write!(
                f,
                "cannot store the new baseline at {}: {reason}. Any previous baseline is \
                 unchanged. Fix the cause and collect again",
                path.display()
            ),
            Self::Stale {
                path,
                started_from,
                current,
            } => write!(
                f,
                "{} changed during the collection. It started from {} and now finds {}. The \
                 current file is unchanged. Collect again to build on it",
                path.display(),
                name(started_from),
                name(current)
            ),
        }
    }
}

impl std::error::Error for StoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}
