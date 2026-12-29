//! Every Cargo setting that a baseline depends on: the merged configuration and the variables that
//! can override it. A setting counts unless it is excluded here by name.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value as Json};

use super::current::text_of;
use crate::nextest::{Nextest, origin_base, origin_file};

/// Settings that change neither what a test compiles nor how it runs. An entry also covers the
/// settings below it and their variables.
const WITHOUT_EFFECT: [&str; 14] = [
    // When Cargo removes old downloads.
    "cache",
    // Defaults of `cargo new`.
    "cargo-new",
    // Programs that supply credentials.
    "credential-alias",
    // A report on what later compilers reject.
    "future-incompat-report",
    // How Cargo downloads. The lockfile holds the checksums.
    "http",
    "net",
    // Where `cargo install` puts programs.
    "install",
    // Where registry crates come from, and credentials. The checksums in the lockfile fix their
    // content. `source` counts, since it can replace a Git dependency, which has no checksum.
    "registries",
    "registry",
    // What Cargo prints.
    "term",
    // How many compilers run at once.
    "build.jobs",
    // How the compiler caches its work, not what it produces.
    "build.incremental",
    // Where Cargo puts what it builds.
    "build.build-dir",
    "build.target-dir",
];

/// Other variables without effect.
const NO_SETTINGS: [&str; 14] = [
    // The same as `build.incremental`.
    "CARGO_INCREMENTAL",
    // Where Cargo keeps downloads and what it builds. Its configuration there counts.
    "CARGO_HOME",
    "CARGO_TARGET_DIR",
    // What Cargo logs.
    "CARGO_LOG",
    // Cargo and nextest set these for each program they start, whatever the value here is.
    "CARGO_BIN_EXE",
    "CARGO_BIN_NAME",
    "CARGO_CFG",
    "CARGO_CRATE_NAME",
    "CARGO_FEATURE",
    "CARGO_MAKEFLAGS",
    "CARGO_MANIFEST",
    "CARGO_PKG",
    "CARGO_PRIMARY_PACKAGE",
    "CARGO_TARGET_TMPDIR",
];

/// By the name of the variable, or by the name that Cargo prints for the setting.
pub(super) struct Settings {
    values: BTreeMap<String, Json>,
    /// The files that Cargo merged into its configuration.
    pub files: BTreeSet<PathBuf>,
}

/// Which part of a value can be a path that starts from the file it stands in.
#[derive(Clone, Copy)]
enum Place {
    /// The value or each of its elements.
    Path,
    /// The same, if it ends with `.json`.
    Specification,
    /// The value, if it has a slash. Any other is a name on `PATH`.
    Program,
    /// The first word or element, as for a program.
    Command,
}

impl Settings {
    pub fn read(nextest: &Nextest) -> io::Result<Self> {
        let config = Json::Object(nextest.cargo_config::<Map<_, _>>()?);
        let origins = nextest.cargo_origins()?;
        let mut leaves = Vec::new();
        collect(&config, &mut Vec::new(), &mut leaves);

        let mut settings = BTreeMap::new();
        for (keys, mut value) in leaves {
            if WITHOUT_EFFECT.iter().any(|entry| covers(entry, &keys)) {
                continue;
            }
            let name = name_of(&keys);
            if let Some(place) = place_of(&keys, &config) {
                locate(&mut value, place, |index| {
                    base_of(&origins, &name, index, &nextest.working_directory)
                })?;
            }
            settings.insert(name, value);
        }
        for (name, value) in nextest.variables() {
            // Cargo ignores a name that is not UTF-8.
            let Ok(name) = name.into_string() else {
                continue;
            };
            let excluded = NO_SETTINGS.iter().any(|entry| starts(&name, entry))
                || WITHOUT_EFFECT
                    .iter()
                    .any(|entry| covers_variable(entry, &name));
            if excluded
                || !(name.starts_with("CARGO_") || name.starts_with("RUSTC") || name == "RUSTFLAGS")
            {
                continue;
            }
            let mut value = match value.to_str() {
                // Cargo ignores it, and its text form can also be the value that Cargo uses.
                None if name.starts_with("CARGO_ENV_") => value.as_encoded_bytes().into(),
                _ => text_of(&value).into(),
            };
            if let Some(place) = place_of_variable(&name) {
                locate(&mut value, place, |_| Ok(nextest.working_directory.clone()))?;
            }
            settings.insert(name, value);
        }
        let files = origins.lines().filter_map(origin_file);
        Ok(Self {
            values: settings,
            files: files.map(Path::to_owned).collect(),
        })
    }

    /// Remove the settings with these names, so that each is part of one input.
    pub fn take(&mut self, wanted: impl Fn(&str) -> bool) -> Map<String, Json> {
        self.values.extract_if(.., |name, _| wanted(name)).collect()
    }

    /// What Cargo's `[env]` table says about a variable: its value and every setting of the entry.
    pub fn variable(&self, name: &str) -> Option<(&str, Vec<&Json>)> {
        let field = |field| self.values.get(&name_of(&["env", name, field]));
        let value = self
            .values
            .get(&name_of(&["env", name]))
            .or_else(|| field("value"))?;
        let entry = [Some(value), field("force")].into_iter().flatten();
        Some((value.as_str().unwrap_or_default(), entry.collect()))
    }
}

/// List every value that is no table, with the keys that lead to it. An empty table counts as a
/// value, since an empty `target.<triple>.<links>` replaces a build script.
fn collect<'a>(value: &'a Json, keys: &mut Vec<&'a str>, leaves: &mut Vec<(Vec<&'a str>, Json)>) {
    let table = match value {
        Json::Object(table) if keys.is_empty() || !table.is_empty() => table,
        _ => {
            leaves.push((keys.clone(), value.clone()));
            return;
        }
    };
    for (key, value) in table {
        keys.push(key);
        collect(value, keys, leaves);
        keys.pop();
    }
}

fn covers(entry: &str, keys: &[&str]) -> bool {
    let mut keys = keys.iter();
    entry
        .split('.')
        .all(|part| keys.next().is_some_and(|key| part == *key))
}

fn covers_variable(entry: &str, name: &str) -> bool {
    let entry = format!("CARGO_{}", entry.to_uppercase().replace(['.', '-'], "_"));
    starts(name, &entry)
}

/// Whether the words of `name`, split at `_`, start with those of `entry`.
fn starts(name: &str, entry: &str) -> bool {
    let rest = name.strip_prefix(entry);
    rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('_'))
}

fn place_of(keys: &[&str], config: &Json) -> Option<Place> {
    match keys {
        ["paths"] | ["patch", .., "path"] => Some(Place::Path),
        ["env", name, "value"] if config["env"][name]["relative"] == true => Some(Place::Path),
        ["build", "target"] => Some(Place::Specification),
        [
            "build",
            "rustc" | "rustc-wrapper" | "rustc-workspace-wrapper",
        ]
        | ["target" | "host", _, "linker"]
        | ["host", "linker"] => Some(Place::Program),
        // `target.<triple>.<links>` can hold any field, and scripts get it as given.
        ["target" | "host", _, "runner"] | ["host", "runner"] => Some(Place::Command),
        _ => None,
    }
}

fn place_of_variable(name: &str) -> Option<Place> {
    // Any other variable, such as `CARGO_ENV_APP_LINKER`, can hold text that a script gets as given.
    let is_target = name.starts_with("CARGO_TARGET_") || name.starts_with("CARGO_HOST_");
    match name.strip_prefix("CARGO_BUILD_").unwrap_or(name) {
        "TARGET" => Some(Place::Specification),
        "RUSTC" | "RUSTC_WRAPPER" | "RUSTC_WORKSPACE_WRAPPER" => Some(Place::Program),
        _ if is_target && name.ends_with("_LINKER") => Some(Place::Program),
        _ if is_target && name.ends_with("_RUNNER") => Some(Place::Command),
        _ => None,
    }
}

/// Put the directory that each relative path in a value starts from in front of it. `base` finds
/// the one of the element with this index. The path stays as given, since `..` after a symbolic
/// link does not lead back.
fn locate(
    value: &mut Json,
    place: Place,
    base: impl Fn(usize) -> io::Result<PathBuf>,
) -> io::Result<()> {
    let is_list = value.is_array();
    let items = match value {
        Json::Array(items) => items.as_mut_slice(),
        value => std::slice::from_mut(value),
    };
    for (index, item) in items.iter_mut().enumerate() {
        let Some(text) = item.as_str() else {
            continue;
        };
        let text = match place {
            // Cargo splits a command at any space.
            Place::Command if !is_list => text.trim_start(),
            _ => text,
        };
        let end = match place {
            Place::Command if index > 0 => break,
            Place::Command if !is_list => text.find(char::is_whitespace),
            _ => None,
        };
        let (path, rest) = text.split_at(end.unwrap_or(text.len()));
        let is_path = match place {
            Place::Path => true,
            Place::Specification => path.ends_with(".json"),
            Place::Program | Place::Command => path.contains('/'),
        };
        if is_path && !Path::new(path).is_absolute() {
            let path = base(index)?.join(path);
            *item = (text_of(path.as_os_str()) + rest).into();
        }
    }
    Ok(())
}

/// The directory that a relative path in a setting starts from. Each element of an array has a
/// line of its own and can come from another file.
fn base_of(
    origins: &str,
    setting: &str,
    index: usize,
    working_directory: &Path,
) -> io::Result<PathBuf> {
    let start = format!("{setting} = ");
    let mut lines = origins.lines().skip_while(|line| !line.starts_with(&start));
    let line = match lines.next() {
        Some(line) if line.ends_with(" = [") => lines.nth(index),
        line => line,
    };
    line.and_then(|line| origin_base(line, working_directory))
        .ok_or_else(|| {
            io::Error::other(format!(
                "cannot tell which directory the relative path in Cargo's `{setting}` starts \
                 from. Write an absolute path"
            ))
        })
}

/// Whether a setting is `target.<any one key>.<field>`. Below `target.<triple>.<links>`, a build
/// script override can hold any field.
pub(super) fn is_target_field(name: &str, field: &str) -> bool {
    let key = name
        .strip_prefix("target.")
        .and_then(|rest| rest.strip_suffix(field)?.strip_suffix('.'));
    key.is_some_and(|key| {
        let quote = ['"', '\'']
            .into_iter()
            .find(|quote| key.starts_with(*quote));
        match quote {
            Some(quote) => key[1..]
                .strip_suffix(quote)
                .is_some_and(|key| !key.contains(quote)),
            None => !key.contains('.'),
        }
    })
}

/// The name of a setting as `cargo config get` prints it.
fn name_of(keys: &[&str]) -> String {
    let quoted = keys.iter().map(|key| {
        let bare = |c: char| c.is_ascii_alphanumeric() || "-_".contains(c);
        if key.chars().all(bare) {
            (*key).to_owned()
        } else if key.contains(['"', '\\']) {
            format!("'{key}'")
        } else {
            format!("\"{key}\"")
        }
    });
    quoted.collect::<Vec<_>>().join(".")
}
