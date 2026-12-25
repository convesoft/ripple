//! The private `RUSTC_WRAPPER` that adds coverage flags to selected crates.
//!
//! It runs outside the user's own wrapper. A compiler cache there sees the flags and keeps
//! instrumented objects apart from ordinary ones.

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::io;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

/// The build directory holds a link to the executable under this name, next to the plan.
/// Finding the plan through the link avoids another variable that tests would inherit.
pub(super) const LINK_NAME: &str = "ripple-rustc-wrapper";
pub(super) const PLAN_NAME: &str = "wrapper-plan.json";
/// The codegen option for each instrumented crate. The collection context names it.
pub(crate) const INSTRUMENTATION: &str = "instrument-coverage";
pub(super) const PLAN_VERSION: u32 = 1;

/// Never changes within one build directory, because its content names the directory.
#[derive(Debug, Deserialize, Serialize)]
pub(super) struct Plan {
    pub version: u32,
    pub workspace_root: PathBuf,
    /// Where Cargo unpacks registry and Git packages.
    pub external_roots: Vec<PathBuf>,
    /// Packages under `external_roots` that can still compile local code.
    pub instrumented_externals: BTreeSet<PathBuf>,
    pub user_wrapper: Option<PathBuf>,
}

impl Plan {
    // @mara implements REQ-INSTRUMENTATION
    pub fn instruments(&self, package_dir: &Path) -> bool {
        !is_under(package_dir, &self.external_roots)
            || self.instrumented_externals.contains(package_dir)
    }
}

pub(super) fn is_under(path: &Path, roots: &[PathBuf]) -> bool {
    roots.iter().any(|root| path.starts_with(root))
}

/// Replace this process with the compiler if Cargo started it through the wrapper link.
/// Returns `None` for an ordinary invocation and an error if the compiler cannot start.
pub fn exec_if_invoked() -> Option<io::Error> {
    let mut args = std::env::args_os();
    let link = PathBuf::from(args.next()?);
    if link.file_name() != Some(OsStr::new(LINK_NAME)) {
        return None;
    }
    let args: Vec<OsString> = args.collect();
    Some(match compiler(link.parent()?, &args) {
        Ok(mut command) => command.exec(),
        Err(error) => error,
    })
}

fn compiler(build_root: &Path, args: &[OsString]) -> io::Result<Command> {
    let plan: Plan = serde_json::from_slice(&std::fs::read(build_root.join(PLAN_NAME))?)?;
    let (rustc, rustc_args) = args
        .split_first()
        .ok_or_else(|| io::Error::other("the wrapper needs the path of rustc"))?;
    let mut command = match &plan.user_wrapper {
        Some(wrapper) => {
            let mut command = Command::new(wrapper);
            command.arg(rustc);
            command
        }
        None => Command::new(rustc),
    };
    command.args(rustc_args);

    // Build scripts can inherit this wrapper. Cargo processes they start must not leave
    // coverage counters in an ordinary target directory.
    let package = std::env::var_os("CARGO_MANIFEST_DIR").map(PathBuf::from);
    if output_dir(rustc_args)?.is_some_and(|dir| dir.starts_with(build_root))
        && package.is_none_or(|package| plan.instruments(&package))
    {
        command.args(["-C", INSTRUMENTATION]);
    }
    Ok(command)
}

fn output_dir(args: &[OsString]) -> io::Result<Option<PathBuf>> {
    if let Some(flag) = args.iter().position(|arg| arg == "--out-dir") {
        return Ok(args.get(flag + 1).map(PathBuf::from));
    }
    // Cargo moves the arguments to a file, one per line, if the command line is too long.
    for file in args
        .iter()
        .filter_map(|arg| arg.to_str()?.strip_prefix('@'))
    {
        let content = std::fs::read_to_string(file)?;
        let mut lines = content.lines();
        if lines.any(|line| line == "--out-dir") {
            return Ok(lines.next().map(PathBuf::from));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::output_dir;
    use std::path::Path;

    #[test]
    fn the_output_directory_is_found_in_an_argument_file() {
        let scratch = tempfile::tempdir().unwrap();
        let file = scratch.path().join("args");
        std::fs::write(&file, "--crate-name\nx\n--out-dir\n/iso/a b\n").unwrap();
        let args = [format!("@{}", file.display()).into()];
        assert_eq!(
            output_dir(&args).unwrap().as_deref(),
            Some(Path::new("/iso/a b"))
        );
    }
}
