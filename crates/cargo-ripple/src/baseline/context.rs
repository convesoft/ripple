//! The inputs that decide whether stored coverage still describes the build and its tests.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::str::FromStr;

use sha2::{Digest, Sha256};

/// Each input of one collection, by name. Two contexts are compatible when they are equal.
// @mara implements ADR-CONTEXT-INPUTS
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Context(pub BTreeMap<InputName, Value>);

/// The text form is stable. The database and the reports use it.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum InputName {
    CollectorBuild,
    Instrumentation,
    Toolchain,
    Nextest,
    Target,
    /// Every manifest without its `metadata` tables.
    Manifests,
    Lockfile,
    Features,
    CompilerFlags,
    CargoProfile,
    NextestProfile,
    /// A declared environment variable, shown as `env:<name>`.
    Environment(String),
    /// A declared file or program that tests read, shown as `runtime:<name>`.
    Runtime(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Value {
    /// Something a person can act on, such as a toolchain version.
    Text(String),
    /// SHA-256 of file content or of a declared environment value, which can be a secret.
    Digest([u8; 32]),
}

/// An input whose value differs. `None` means that the side lacks the input.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Mismatch {
    pub input: InputName,
    pub baseline: Option<Value>,
    pub current: Option<Value>,
}

impl Context {
    /// Every difference from `current`, in the order of the names. Empty when compatible.
    pub fn differences(&self, current: &Self) -> Vec<Mismatch> {
        let names: BTreeSet<_> = self.0.keys().chain(current.0.keys()).collect();
        names
            .into_iter()
            .filter(|name| self.0.get(name) != current.0.get(name))
            .map(|name| Mismatch {
                input: name.clone(),
                baseline: self.0.get(name).cloned(),
                current: current.0.get(name).cloned(),
            })
            .collect()
    }
}

impl Value {
    pub fn digest_of(bytes: impl AsRef<[u8]>) -> Self {
        Self::Digest(Sha256::digest(bytes).into())
    }
}

const FIXED: [(&str, InputName); 11] = [
    ("collector-build", InputName::CollectorBuild),
    ("instrumentation", InputName::Instrumentation),
    ("toolchain", InputName::Toolchain),
    ("nextest", InputName::Nextest),
    ("target", InputName::Target),
    ("manifests", InputName::Manifests),
    ("lockfile", InputName::Lockfile),
    ("features", InputName::Features),
    ("compiler-flags", InputName::CompilerFlags),
    ("cargo-profile", InputName::CargoProfile),
    ("nextest-profile", InputName::NextestProfile),
];

impl fmt::Display for InputName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Environment(name) => write!(f, "env:{name}"),
            Self::Runtime(name) => write!(f, "runtime:{name}"),
            fixed => {
                let text = FIXED.iter().find(|(_, name)| name == fixed);
                f.write_str(text.map_or("", |(text, _)| text))
            }
        }
    }
}

/// The text names no input that this build knows.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UnknownInput(pub String);

impl FromStr for InputName {
    type Err = UnknownInput;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let declared = |name: &str| (!name.is_empty()).then(|| name.to_owned());
        if let Some(name) = text.strip_prefix("env:").and_then(declared) {
            return Ok(Self::Environment(name));
        }
        if let Some(name) = text.strip_prefix("runtime:").and_then(declared) {
            return Ok(Self::Runtime(name));
        }
        FIXED
            .iter()
            .find(|(fixed, _)| *fixed == text)
            .map(|(_, name)| name.clone())
            .ok_or_else(|| UnknownInput(text.to_owned()))
    }
}
