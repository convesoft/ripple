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
pub(super) const PLAN_VERSION: u32 = 2;
/// The extension of a [`Unit`], which lies beside the dependency file that rustc writes.
pub(super) const UNIT_EXTENSION: &str = "ripple-unit";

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
    /// Whether a setting of the user names the compiler. It can be a script that adds flags.
    pub user_compiler: bool,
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

/// How one instrumented crate was compiled. Only the wrapper sees the flags from every source, and
/// Cargo does not start it again for a crate that it reuses.
#[derive(Debug, Deserialize, Serialize)]
pub(super) struct Unit {
    /// The directory of the package, as Cargo names it.
    pub package: Option<PathBuf>,
    /// Whether the compiler can have named a source by another path than its own.
    pub renames_paths: bool,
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
    let arguments = Arguments::read(rustc_args)?;
    if let Some(dir) = arguments.value("--out-dir")
        && Path::new(dir).starts_with(build_root)
        && package
            .as_ref()
            .is_none_or(|package| plan.instruments(package))
    {
        command.args(["-C", INSTRUMENTATION]);
        let unit = Unit {
            package,
            // Nothing shows what another program adds.
            renames_paths: plan.user_wrapper.is_some()
                || plan.user_compiler
                || !is_toolchain_compiler(rustc)
                || arguments.can_rename_paths(),
        };
        if let Some(name) = arguments.unit_name() {
            let file = Path::new(dir).join(format!("{name}.{UNIT_EXTENSION}"));
            std::fs::write(file, serde_json::to_vec(&unit)?)?;
        }
    }
    Ok(command)
}

/// Whether Cargo starts the compiler of a toolchain directly or through rustup. A script in its
/// place, or a workspace wrapper, can add flags.
fn is_toolchain_compiler(program: &OsStr) -> bool {
    let found = if program.as_encoded_bytes().contains(&b'/') {
        Some(program.into())
    } else {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let mut programs = std::env::split_paths(&path).map(|dir| dir.join(program));
        programs.find(|program| program.is_file())
    };
    let Some(program) = found.and_then(|program: PathBuf| program.canonicalize().ok()) else {
        return false;
    };
    program.file_name() == Some(OsStr::new("rustup"))
        || program.ends_with("bin/rustc")
            && program
                .ancestors()
                .nth(2)
                .is_some_and(|sysroot| sysroot.join("lib/rustlib").is_dir())
}

/// The arguments of rustc, with those that Cargo or a flag of the user moved to a file.
struct Arguments {
    list: Vec<OsString>,
    /// Whether every such file was readable.
    complete: bool,
}

impl Arguments {
    fn read(args: &[OsString]) -> io::Result<Self> {
        let mut arguments = Self {
            list: Vec::new(),
            complete: true,
        };
        let mut failure = None;
        for arg in args {
            match arg.to_str().and_then(|arg| arg.strip_prefix('@')) {
                // One argument per line.
                Some(file) => match std::fs::read_to_string(file) {
                    Ok(content) => arguments.list.extend(content.lines().map(OsString::from)),
                    Err(error) => failure = Some(error),
                },
                None => arguments.list.push(arg.clone()),
            }
        }
        arguments.complete = failure.is_none();
        match failure {
            // Cargo's own file can hold the directory, and the crate would lack its counters.
            Some(error) if arguments.value("--out-dir").is_none() => Err(error),
            _ => Ok(arguments),
        }
    }

    /// The argument after `flag`, which is how Cargo passes a value.
    fn value(&self, flag: &str) -> Option<&OsStr> {
        let index = self.list.iter().position(|arg| arg == flag)?;
        self.list.get(index + 1).map(OsString::as_os_str)
    }

    /// The name of rustc's output files, without an extension.
    fn unit_name(&self) -> Option<String> {
        let texts = self.list.iter().filter_map(|arg| arg.to_str());
        let mut suffixes = texts.filter_map(|arg| arg.strip_prefix("extra-filename="));
        let suffix = suffixes.next().unwrap_or_default();
        Some(self.value("--crate-name")?.to_str()?.to_owned() + suffix)
    }

    /// Looks for `--remap-path-prefix` and `-Z remap-*`. Cargo turns `trim-paths` into these.
    fn can_rename_paths(&self) -> bool {
        // Other short flags can precede `Z` in one argument.
        let mut after_z = false;
        !self.complete
            || self.list.iter().any(|arg| {
                let arg = arg.to_string_lossy();
                let is_flag = arg.starts_with('-');
                let renames = arg.contains("remap") && (is_flag || after_z);
                after_z = is_flag && !arg.starts_with("--") && arg.ends_with('Z');
                renames
            })
    }
}

#[cfg(test)]
mod tests {
    use super::Arguments;
    use std::ffi::{OsStr, OsString};

    #[test]
    fn the_output_directory_is_found_in_an_argument_file() {
        let scratch = tempfile::tempdir().unwrap();
        let file = scratch.path().join("args");
        std::fs::write(&file, "--crate-name\nx\n--out-dir\n/iso/a b\n").unwrap();
        let args = [format!("@{}", file.display()).into()];
        assert_eq!(
            Arguments::read(&args).unwrap().value("--out-dir"),
            Some(OsStr::new("/iso/a b"))
        );
    }

    // @mara verifies ADR-BASELINE-VALUE
    #[test]
    fn every_flag_that_can_rename_a_path_is_found() {
        let scratch = tempfile::tempdir().unwrap();
        let file = scratch.path().join("args");
        std::fs::write(&file, "--remap-path-prefix\na=b\n").unwrap();
        let in_file = format!("@{}", file.display());
        let missing = format!("@{}/missing", scratch.path().display());
        let renames = |flags: &[&str]| {
            let cargo = ["--crate-name", "remap", "--out-dir", "/out/remap"];
            let args: Vec<_> = cargo.iter().chain(flags).map(OsString::from).collect();
            Arguments::read(&args).unwrap().can_rename_paths()
        };
        for flags in [
            &["--remap-path-prefix", "a=b"][..],
            &["--remap-path-prefix=a=b"],
            &["-Z", "remap-cwd-prefix=b"],
            &["-Zremap_cwd_prefix=b"],
            &["-gZ", "remap-cwd-prefix=b"],
            &["-Zremap-path-scope=all"],
            &[&in_file],
            &[&missing],
        ] {
            assert!(renames(flags), "{flags:?}");
        }
        assert!(!renames(&["-C", "opt-level=0", "--extern", "remap=/x"]));
    }
}
