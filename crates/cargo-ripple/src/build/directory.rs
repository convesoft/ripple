//! Which directories a caller can choose for the instrumented build.

use std::fs;
use std::path::{Path, PathBuf};

use crate::baseline::store::{StoreError, destination, displaced_by, held_by};
use crate::config::Workspace;

/// The directory that `path` leads to, or why the build cannot go there. This writes nothing.
///
/// `path` starts from the working directory. The directory need not exist yet.
// @mara implements REQ-BUILD-DIRECTORY
// @mara implements ADR-BUILD-DIRECTORY
pub(crate) fn usable(
    path: &Path,
    workspace: &Workspace,
    baseline: &Path,
) -> Result<PathBuf, String> {
    let reason = |error: StoreError| error.reason();
    let is_other = |path: &&Path| fs::metadata(path).is_ok_and(|found| !found.is_dir());
    if let Some(other) = path.ancestors().find(is_other) {
        return Err(format!("{} is not a directory", other.display()));
    }
    let directory = destination(path).map_err(reason)?;
    let shown = directory.display();
    // Cargo takes one of the paths below as text.
    if directory.to_str().is_none() {
        return Err(format!("the path {shown} is not valid UTF-8"));
    }
    for ordinary in &workspace.ordinary_directories {
        let ordinary = destination(ordinary).map_err(reason)?;
        if ordinary.starts_with(&directory) {
            return Err(format!(
                "ordinary builds of the workspace write to {}, and an instrumented program in \
                 {shown} could take the place of an ordinary one",
                ordinary.display()
            ));
        }
    }
    for package in workspace.directories() {
        let package = destination(package).map_err(reason)?;
        if package.starts_with(&directory) {
            return Err(format!(
                "{shown} holds sources of the workspace, such as {}",
                package.display()
            ));
        }
    }
    let displaced = displaced_by(path, baseline).map_err(reason)?;
    let taken = match displaced {
        Some(taken) => Some(taken),
        None => held_by(&directory, baseline).map_err(reason)?,
    };
    match taken {
        Some(taken) => Err(format!(
            "{} belongs to the baseline at {}, which a build in {shown} could damage",
            taken.display(),
            baseline.display()
        )),
        None => Ok(directory),
    }
}
