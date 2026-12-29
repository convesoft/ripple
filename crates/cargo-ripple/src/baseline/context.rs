//! The inputs that decide whether stored coverage still describes the build and its tests.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io::{self, ErrorKind, Read};
use std::str::FromStr;

use sha2::{Digest, Sha256};

use super::current::NOT_UTF8;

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
    /// The packages whose features Cargo unifies.
    Packages,
    Features,
    CompilerFlags,
    CargoProfile,
    NextestProfile,
    /// Every option of the request that Ripple does not know.
    Options,
    /// Every setting of Cargo that no input above holds.
    CargoConfiguration,
    /// A declared environment variable, shown as `env:<name>`.
    Environment(String),
    /// A variable that a build script of a local package names with `rerun-if-env-changed`, shown as
    /// `build-env:<name>`. The names come from the build that the baseline describes.
    ScriptEnvironment(String),
    /// A declared file or program that tests read, shown as `runtime:<name>`.
    Runtime(String),
    /// A declared file that the workspace builds, shown as `built:<name>`. Only the declaration is
    /// an input, so the value never changes.
    // @mara implements ADR-BUILT-FILES
    Built(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Value {
    /// Something a person can act on, such as a toolchain version.
    Text(String),
    /// SHA-256 of file content or of the value of an environment variable, which can be a secret.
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

    /// The variables that the build scripts name.
    pub(crate) fn script_variables(&self) -> BTreeSet<String> {
        let names = self.0.keys().filter_map(|name| match name {
            InputName::ScriptEnvironment(name) => Some(name.clone()),
            _ => None,
        });
        names.collect()
    }

    /// The variables of build scripts that Cargo takes for unset, although the scripts see a value.
    pub(crate) fn unclear_script_variables(&self) -> BTreeSet<String> {
        let unclear = Value::Text(NOT_UTF8.into());
        let mut names = self.script_variables();
        names.retain(|name| {
            let input = InputName::ScriptEnvironment(name.clone());
            self.0.get(&input) == Some(&unclear)
        });
        names
    }

    /// Take these inputs from `later` in place of the own ones. Only the build shows which variables
    /// its scripts name. The variables of this process do not change, and a change to Cargo's
    /// `[env]` table shows in [`InputName::CargoConfiguration`], so no other change is hidden.
    // @mara implements ADR-CONTEXT-INPUTS
    pub(crate) fn take_script_variables(&mut self, later: &Self) {
        let is_script = |name: &InputName| matches!(name, InputName::ScriptEnvironment(_));
        self.0.retain(|name, _| !is_script(name));
        let named = later.0.iter().filter(|(name, _)| is_script(name));
        self.0
            .extend(named.map(|(name, value)| (name.clone(), value.clone())));
    }
}

impl Value {
    pub fn digest_of(bytes: impl AsRef<[u8]>) -> Self {
        Self::Digest(Sha256::digest(bytes).into())
    }

    pub(crate) fn digest_from(mut content: impl Read) -> io::Result<Self> {
        let mut hasher = Sha256::new();
        let mut buffer = vec![0; 64 * 1024];
        loop {
            match content.read(&mut buffer) {
                Ok(0) => return Ok(Self::Digest(hasher.finalize().into())),
                Ok(length) => hasher.update(&buffer[..length]),
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
    }
}

/// The form for people and reports. A digest reads as `sha256:` and 64 hexadecimal digits.
impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text(text) => f.write_str(text),
            Self::Digest(digest) => {
                f.write_str("sha256:")?;
                digest.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
            }
        }
    }
}

/// Explains the difference to a person.
impl fmt::Display for Mismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let input = &self.input;
        match (&self.baseline, &self.current) {
            (Some(baseline), Some(current)) => {
                write!(
                    f,
                    "`{input}` was {baseline} at the collection and is now {current}"
                )
            }
            (None, Some(current)) => write!(
                f,
                "the baseline does not record `{input}`, which is now {current}"
            ),
            (Some(baseline), None) => write!(
                f,
                "the baseline records `{input}` as {baseline}, but it is no longer an input"
            ),
            (None, None) => write!(f, "`{input}` has no value on either side"),
        }
    }
}

const FIXED: [(&str, InputName); 14] = [
    ("collector-build", InputName::CollectorBuild),
    ("instrumentation", InputName::Instrumentation),
    ("toolchain", InputName::Toolchain),
    ("nextest", InputName::Nextest),
    ("target", InputName::Target),
    ("manifests", InputName::Manifests),
    ("lockfile", InputName::Lockfile),
    ("packages", InputName::Packages),
    ("features", InputName::Features),
    ("compiler-flags", InputName::CompilerFlags),
    ("cargo-profile", InputName::CargoProfile),
    ("nextest-profile", InputName::NextestProfile),
    ("options", InputName::Options),
    ("cargo-configuration", InputName::CargoConfiguration),
];

impl fmt::Display for InputName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Environment(name) => write!(f, "env:{name}"),
            Self::ScriptEnvironment(name) => write!(f, "build-env:{name}"),
            Self::Runtime(name) => write!(f, "runtime:{name}"),
            Self::Built(name) => write!(f, "built:{name}"),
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
        if let Some(name) = text.strip_prefix("build-env:").and_then(declared) {
            return Ok(Self::ScriptEnvironment(name));
        }
        if let Some(name) = text.strip_prefix("runtime:").and_then(declared) {
            return Ok(Self::Runtime(name));
        }
        if let Some(name) = text.strip_prefix("built:").and_then(declared) {
            return Ok(Self::Built(name));
        }
        FIXED
            .iter()
            .find(|(fixed, _)| *fixed == text)
            .map(|(_, name)| name.clone())
            .ok_or_else(|| UnknownInput(text.to_owned()))
    }
}
