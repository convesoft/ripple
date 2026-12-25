//! Links declared runtime files into the private build directory, where the tests of a collection
//! look for them.

use std::collections::BTreeSet;
use std::fs::{self, File, TryLockError};
use std::io::{self, ErrorKind};
use std::os::unix::fs::symlink;
use std::path::{Component, Path, PathBuf};
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::BuildConfig;
use crate::config::real;
use crate::process;

const LOCK_NAME: &str = "collection.lock";
const RECORD_NAME: &str = "links.json";
const RECORD_VERSION: u32 = 1;

/// The private build directory while one collection has it to itself.
#[derive(Debug)]
pub(crate) struct Reserved<'a> {
    config: &'a BuildConfig,
    /// The lock ends with the file.
    _lock: File,
}

/// What Ripple put into the private build directory. Every path starts there.
#[derive(Debug, Default, Deserialize, Serialize)]
struct Record {
    version: u32,
    links: BTreeSet<Link>,
    /// The directories that did not exist before.
    directories: BTreeSet<PathBuf>,
}

#[derive(Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
struct Link {
    path: PathBuf,
    target: PathBuf,
}

/// An ordinary output directory and its private counterpart.
struct Counterpart {
    /// Canonical.
    ordinary: PathBuf,
    /// As seen from the private build directory.
    private: &'static str,
}

impl BuildConfig {
    /// Wait for every other collection in this build directory, then remove the links of the last
    /// one. Cargo could otherwise write through them. Drop the result after the tests have ended.
    // @mara implements ADR-RUNTIME-LINKS
    pub(crate) fn reserve(&self) -> io::Result<Reserved<'_>> {
        let path = self.root.join(LOCK_NAME);
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .map_err(cannot("open", &path))?;
        let mut is_waiting = false;
        loop {
            match lock.try_lock() {
                Ok(()) => break,
                Err(TryLockError::WouldBlock) => {}
                Err(TryLockError::Error(error)) => return Err(cannot("lock", &path)(error)),
            }
            process::check()?;
            if !is_waiting {
                eprintln!(
                    "ripple: waiting for another collection in {}",
                    self.root.display()
                );
                is_waiting = true;
            }
            thread::sleep(Duration::from_millis(100));
        }
        self.remove_links()?;
        Ok(Reserved {
            config: self,
            _lock: lock,
        })
    }

    fn remove_links(&self) -> io::Result<()> {
        let path = self.root.join(RECORD_NAME);
        let record: Record = match fs::read(&path) {
            Ok(content) => serde_json::from_slice(&content).map_err(|error| {
                io::Error::other(format!(
                    "cannot read {}: {error}. Remove {}",
                    path.display(),
                    self.root.display()
                ))
            })?,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(cannot("read", &path)(error)),
        };
        if record.version != RECORD_VERSION {
            return Err(io::Error::other(format!(
                "{} has the unknown version {}. Remove {}",
                path.display(),
                record.version,
                self.root.display()
            )));
        }
        for Link { path, target } in &record.links {
            // Cargo replaces a link that has the place of an output.
            let place = self.root.join(path);
            if self.obstacle(path)? == Some(place.clone())
                && fs::read_link(&place).is_ok_and(|found| found == *target)
            {
                fs::remove_file(&place).map_err(cannot("remove", &place))?;
            }
        }
        // The deepest first.
        for path in record.directories.iter().rev() {
            let place = self.root.join(path);
            if self.obstacle(path)? != Some(place.clone()) {
                continue;
            }
            match fs::remove_dir(&place) {
                Err(error)
                    if !matches!(
                        error.kind(),
                        ErrorKind::DirectoryNotEmpty | ErrorKind::NotADirectory
                    ) =>
                {
                    return Err(cannot("remove", &place)(error));
                }
                _ => {}
            }
        }
        fs::remove_file(&path).map_err(cannot("remove", &path))
    }

    /// The first thing on the way to `path` that is no directory, or what lies at `path` itself.
    /// Neither follows a link.
    fn obstacle(&self, path: &Path) -> io::Result<Option<PathBuf>> {
        let mut place = self.root.clone();
        let mut components = path.components().peekable();
        while let Some(component) = components.next() {
            place.push(component);
            match fs::symlink_metadata(&place) {
                Ok(found) if found.is_dir() && components.peek().is_some() => {}
                Ok(_) => return Ok(Some(place)),
                Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
                Err(error) => return Err(cannot("read", &place)(error)),
            }
        }
        Ok(None)
    }

    /// `requested` is the target directory that the request names in place of the configured one.
    fn counterparts(&self, requested: Option<PathBuf>) -> Vec<Counterpart> {
        let [target, build] = [self.output_dirs.first(), self.output_dirs.last()];
        // Without a setting of its own, the build directory follows the target directory.
        let build = build.filter(|build| Some(*build) != target);
        let target = requested.as_ref().or(target);
        [(target, "target"), (build.or(target), "build")]
            .into_iter()
            .filter_map(|(ordinary, private)| {
                let ordinary = real(ordinary?);
                Some(Counterpart { ordinary, private })
            })
            .collect()
    }
}

impl Reserved<'_> {
    /// Link every declared path that lies below an ordinary output directory and exists. Call this
    /// after the build, so that it meets what the build put there. Nothing is ever replaced.
    // @mara implements REQ-RUNTIME-FILES
    // @mara implements ADR-RUNTIME-LINKS
    pub(crate) fn link<'a>(
        &self,
        declared: impl IntoIterator<Item = (&'a String, PathBuf)>,
        requested: Option<PathBuf>,
    ) -> io::Result<()> {
        let counterparts = self.config.counterparts(requested);
        let mut record = Record {
            version: RECORD_VERSION,
            ..Record::default()
        };
        for (name, path) in declared {
            let exists = exists(&path)?;
            for Counterpart { ordinary, private } in &counterparts {
                let Some(below) = below(ordinary, &path) else {
                    continue;
                };
                if below.components().any(|part| part == Component::ParentDir) {
                    return Err(io::Error::other(format!(
                        "the declared runtime path `{name}` goes up again below {}. Write it \
                         without `..`",
                        ordinary.display()
                    )));
                }
                let link = Path::new(private).join(&below);
                if let Some(place) = self.config.obstacle(&link)? {
                    return Err(io::Error::other(format!(
                        "the tests need the declared runtime path `{name}` at {}, but {} exists \
                         there already. If the build makes it, remove `{name}` from `runtime`. \
                         Otherwise remove {}",
                        self.config.root.join(&link).display(),
                        place.display(),
                        place.display()
                    )));
                }
                if exists {
                    record.links.insert(Link {
                        path: link,
                        target: ordinary.join(&below),
                    });
                }
            }
        }
        self.create(record)
    }

    fn create(&self, mut record: Record) -> io::Result<()> {
        // The link of a directory leads to everything below it.
        let paths: BTreeSet<_> = record.links.iter().map(|link| link.path.clone()).collect();
        let is_covered = |path: &Path| path.ancestors().skip(1).any(|above| paths.contains(above));
        record.links.retain(|link| !is_covered(&link.path));
        if record.links.is_empty() {
            return Ok(());
        }
        let root = &self.config.root;
        for link in &record.links {
            for above in link.path.ancestors().skip(1) {
                if !above.as_os_str().is_empty() && !root.join(above).exists() {
                    record.directories.insert(above.into());
                }
            }
        }
        // A killed collection must leave nothing that this does not name.
        let staged = root.join(format!("{RECORD_NAME}.staged"));
        fs::write(&staged, serde_json::to_vec_pretty(&record)?)
            .and_then(|()| fs::rename(&staged, root.join(RECORD_NAME)))
            .map_err(cannot("write", &staged))?;
        // Both fail if something took the place in the meantime.
        for path in &record.directories {
            let place = root.join(path);
            fs::create_dir(&place).map_err(cannot("create", &place))?;
        }
        for Link { path, target } in &record.links {
            let place = root.join(path);
            symlink(target, &place).map_err(cannot("create", &place))?;
        }
        Ok(())
    }
}

/// Whether a test finds something at the path. The context calls the rest `missing`.
fn exists(path: &Path) -> io::Result<bool> {
    match fs::metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            Ok(false)
        }
        Err(error) => Err(cannot("read", path)(error)),
    }
}

/// `path` as seen from the canonical `directory`, if it leads there by its text or through a link.
fn below(directory: &Path, path: &Path) -> Option<PathBuf> {
    let mut above = path.ancestors().skip(1);
    let above = above.find(|above| real(above) == directory)?;
    let below = path.strip_prefix(above).ok()?;
    // Without this, a slash at the end would stay.
    Some(below.components().collect())
}

fn cannot(action: &str, path: &Path) -> impl FnOnce(io::Error) -> io::Error {
    let what = format!("cannot {action} {}", path.display());
    move |error| io::Error::new(error.kind(), format!("{what}: {error}"))
}
