//! A disposable directory with its own environment for the real Cargo and nextest.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::path::PathBuf;

pub struct Project {
    _scratch: tempfile::TempDir,
    /// Holds `ws`, the workspace.
    pub base: PathBuf,
    /// The complete environment. `SCRATCH` leads the tests of the fixture to `base`.
    pub environment: BTreeMap<OsString, OsString>,
}

impl Project {
    pub fn new() -> Self {
        let scratch = tempfile::tempdir().unwrap();
        let base = scratch.path().canonicalize().unwrap();
        // Drop what the outer Cargo and nextest set, except the choice of toolchain.
        let mut environment: BTreeMap<_, _> = std::env::vars_os()
            .filter(|(name, _)| {
                let name = name.to_string_lossy();
                name == "CARGO"
                    || !["CARGO", "NEXTEST", "RUSTC", "RUSTFLAGS", "LLVM_", "GIT_"]
                        .iter()
                        .any(|prefix| name.starts_with(prefix))
            })
            .collect();
        environment.insert("CARGO_HOME".into(), base.join("cargo-home").into());
        environment.insert("SCRATCH".into(), base.clone().into());
        Self {
            _scratch: scratch,
            base,
            environment,
        }
    }

    pub fn write(&self, path: &str, content: &str) {
        let path = self.base.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }
}
