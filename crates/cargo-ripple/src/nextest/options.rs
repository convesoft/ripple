//! What each option of `cargo nextest` means to Ripple. An option in none of these lists counts as
//! an input, so a new one can cost a full suite but never lose a test.

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;

/// The long name of an option, and whether a value follows it.
type Known = (&'static str, bool);

/// Ripple reads these by name.
const READ: [Known; 15] = [
    ("--package", true),
    ("--exclude", true),
    ("--workspace", false),
    ("--all", false),
    ("--features", true),
    ("--all-features", false),
    ("--no-default-features", false),
    ("--release", false),
    ("--cargo-profile", true),
    ("--target", true),
    ("--manifest-path", true),
    ("--config", true),
    ("--profile", true),
    ("--config-file", true),
    ("--tool-config-file", true),
];

/// These change neither what a test compiles nor how it runs.
const WITHOUT_EFFECT: [Known; 45] = [
    // Which of the built tests run. Eligibility is not part of the context.
    ("--filterset", true),
    ("--filter-expr", true),
    ("--ignore-default-filter", false),
    ("--partition", true),
    ("--platform-filter", true),
    ("--rerun", true),
    ("--run-ignored", true),
    // How many run at once, how often, and when nextest gives up.
    ("--test-threads", true),
    ("--jobs", true),
    ("--retries", true),
    ("--flaky-result", true),
    ("--fail-fast", false),
    ("--ff", false),
    ("--no-fail-fast", false),
    ("--nff", false),
    ("--max-fail", true),
    ("--no-tests", true),
    // What nextest and Cargo print.
    ("--cargo-message-format", true),
    ("--cargo-quiet", false),
    ("--cargo-verbose", false),
    ("--color", true),
    ("--failure-output", true),
    ("--final-status-level", true),
    ("--future-incompat-report", false),
    ("--help", false),
    ("--hide-progress-bar", false),
    ("--list-type", true),
    ("--max-progress-running", true),
    ("--message-format", true),
    ("--message-format-version", true),
    ("--no-capture", false),
    ("--no-input-handler", false),
    ("--no-output-indent", false),
    ("--no-pager", false),
    ("--show-progress", true),
    ("--status-level", true),
    ("--success-output", true),
    ("--timings", false),
    ("--verbose", false),
    // How Cargo works. The lockfile records what it resolved.
    ("--build-jobs", true),
    ("--frozen", false),
    ("--locked", false),
    ("--offline", false),
    ("--target-dir", true),
    // Whether nextest accepts its version. The version is an input.
    ("--override-version-check", false),
];

/// These run tests that an earlier build made, so no option or file here describes them.
const REUSED_BUILD: [Known; 10] = [
    ("--archive-file", true),
    ("--archive-format", true),
    ("--binaries-metadata", true),
    ("--build-dir-remap", true),
    ("--cargo-metadata", true),
    ("--extract-overwrite", false),
    ("--extract-to", true),
    ("--persist-extract-tempdir", false),
    ("--target-dir-remap", true),
    ("--workspace-remap", true),
];

/// Cargo reads these. The context records them as they are given, without reading them by name.
const CARGO: [Known; 12] = [
    ("--lib", false),
    ("--bin", true),
    ("--bins", false),
    ("--example", true),
    ("--examples", false),
    ("--test", true),
    ("--tests", false),
    ("--bench", true),
    ("--benches", false),
    ("--all-targets", false),
    ("--ignore-rust-version", false),
    ("-Z", true),
];

/// Nextest takes the last value of these, or all of them. It accepts any other value only once.
const REPEATED: [&str; 14] = [
    "--package",
    "--exclude",
    "--features",
    "--config",
    "--tool-config-file",
    "--filterset",
    "--filter-expr",
    "--cargo-message-format",
    "--message-format",
    "--bin",
    "--example",
    "--test",
    "--bench",
    "-Z",
];

const SHORT: [(u8, &str); 11] = [
    (b'E', "--filterset"),
    (b'F', "--features"),
    (b'P', "--profile"),
    (b'R', "--rerun"),
    (b'T', "--message-format"),
    (b'Z', "-Z"),
    (b'h', "--help"),
    (b'j', "--test-threads"),
    (b'p', "--package"),
    (b'r', "--release"),
    (b'v', "--verbose"),
];

#[derive(Debug, Default)]
pub(super) struct Options {
    /// Each option of the lists under its long name, in order.
    known: Vec<(&'static str, Option<OsString>)>,
    /// Each option that decides an input without being read by name.
    pub other: Vec<Other>,
    /// The filters by test name.
    words: Vec<OsString>,
    /// What is wrong with the first option that nextest would reject.
    problem: Option<String>,
}

/// The options of one request, sorted by the command that takes them.
#[derive(Debug, Default)]
pub(crate) struct Parts {
    /// Every Cargo command accepts these.
    pub global: Vec<OsString>,
    /// For `cargo test`.
    pub build: Vec<OsString>,
    /// For every nextest command, without the options above.
    pub suite: Vec<OsString>,
    /// As `suite`, but for every package and target of the workspace. The features stay.
    pub whole: Vec<OsString>,
    /// Which of the built tests are eligible.
    pub filters: Vec<OsString>,
    /// Only for `cargo nextest run`.
    pub run: Vec<OsString>,
}

/// An option that the context cannot read by name.
#[derive(Debug)]
pub(crate) struct Other {
    pub name: OsString,
    /// What the same argument holds after the name, and the next word, which can be the value.
    pub values: Vec<OsString>,
}

impl Options {
    pub fn parse(args: &[OsString]) -> Self {
        let mut options = Self::default();
        let mut args = args.iter().peekable();
        while let Some(arg) = args.next() {
            let bytes = arg.as_bytes();
            // As in nextest, a separate value cannot look like an option. A number can be negative.
            let mut next = || {
                args.next_if(|next| match next.as_bytes() {
                    [b'-', rest @ ..] => rest.first().is_some_and(u8::is_ascii_digit),
                    _ => true,
                })
                .cloned()
            };
            // Any other word is a test name filter.
            if !bytes.starts_with(b"-") {
                options.words.push(arg.clone());
                continue;
            }
            if bytes.starts_with(b"--") {
                let end = bytes.iter().position(|byte| *byte == b'=');
                let Some((name, takes_value)) = known(&bytes[..end.unwrap_or(bytes.len())]) else {
                    let given = end.map(|end| os_string(&bytes[end + 1..]));
                    options.other.push(Other {
                        name: os_string(&bytes[..end.unwrap_or(bytes.len())]),
                        values: given.into_iter().chain(next()).collect(),
                    });
                    continue;
                };
                let value = match end {
                    Some(end) => Some(os_string(&bytes[end + 1..])),
                    None if takes_value => next(),
                    None => None,
                };
                options.add((name, takes_value), value);
                continue;
            }
            // Options without a value can share one argument with a last one that takes a value.
            let mut cluster = &bytes[1..];
            loop {
                let option = cluster.split_first().and_then(|(letter, rest)| {
                    let (_, name) = SHORT.iter().find(|(short, _)| short == letter)?;
                    Some((known(name.as_bytes())?, rest))
                });
                let Some(((name, takes_value), rest)) = option else {
                    let (letter, rest) = cluster.split_at(cluster.len().min(1));
                    let given = (!rest.is_empty()).then(|| os_string(rest));
                    options.other.push(Other {
                        name: os_string(&[b"-", letter].concat()),
                        values: given.into_iter().chain(next()).collect(),
                    });
                    break;
                };
                let value = match rest {
                    _ if !takes_value => None,
                    [] => next(),
                    _ => Some(os_string(rest.strip_prefix(b"=").unwrap_or(rest))),
                };
                options.add((name, takes_value), value);
                if takes_value || rest.is_empty() {
                    break;
                }
                cluster = rest;
            }
        }
        options
    }

    fn add(&mut self, (name, takes_value): Known, value: Option<OsString>) {
        if takes_value {
            // Cargo rejects an empty path as well.
            let missing = value
                .as_ref()
                .is_none_or(|value| name == "--manifest-path" && value.is_empty());
            let known = self.known.iter().any(|(option, _)| *option == name);
            if missing {
                let problem = || format!("the option `{name}` needs a value");
                self.problem.get_or_insert_with(problem);
            } else if known && !REPEATED.contains(&name) {
                let problem = || format!("the option `{name}` is given more than once");
                self.problem.get_or_insert_with(problem);
            }
        }
        if CARGO.iter().any(|(option, _)| *option == name) {
            self.other.push(Other {
                name: name.into(),
                values: value.into_iter().collect(),
            });
        } else {
            self.known.push((name, value));
        }
    }

    /// Sort the options for a build, a listing, and a run. The error names an option that has no
    /// place in any of them.
    pub fn parts(self) -> Result<Parts, OsString> {
        let mut parts = Parts {
            filters: self.words,
            whole: vec!["--workspace".into(), "--all-targets".into()],
            ..Parts::default()
        };
        for Other { name, values } in self.other {
            let known = CARGO.iter().find(|(option, _)| name == *option);
            let Some((option, _)) = known else {
                return Err(name);
            };
            let arg = joined(option, values.first());
            if *option == "-Z" {
                parts.global.push(arg);
            } else {
                if *option == "--ignore-rust-version" {
                    parts.whole.push(arg.clone());
                }
                parts.build.push(arg.clone());
                parts.suite.push(arg);
            }
        }
        for (name, value) in self.known {
            let arg = joined(name, value.as_ref());
            match name {
                "--config" | "--frozen" | "--locked" | "--offline" => parts.global.push(arg),
                // [`Nextest::manifest_path`](super::Nextest::manifest_path) gives it to every part.
                "--manifest-path" => {}
                "--package" | "--exclude" | "--workspace" | "--all" => {
                    parts.build.push(arg.clone());
                    parts.suite.push(arg);
                }
                "--features"
                | "--all-features"
                | "--no-default-features"
                | "--release"
                | "--target" => {
                    parts.build.push(arg.clone());
                    parts.whole.push(arg.clone());
                    parts.suite.push(arg);
                }
                // Nextest gave its own meaning to the names that Cargo uses.
                "--cargo-profile" => {
                    parts.build.push(joined("--profile", value.as_ref()));
                    parts.whole.push(arg.clone());
                    parts.suite.push(arg);
                }
                "--build-jobs" => {
                    parts.build.push(joined("--jobs", value.as_ref()));
                    parts.whole.push(arg.clone());
                    parts.suite.push(arg);
                }
                "--profile"
                | "--config-file"
                | "--tool-config-file"
                | "--override-version-check" => {
                    parts.whole.push(arg.clone());
                    parts.suite.push(arg);
                }
                // Nextest leaves the binaries of the other platform out of a listing without
                // saying so. Among the common options, it would make them look deleted.
                "--platform-filter"
                | "--filterset"
                | "--filter-expr"
                | "--ignore-default-filter"
                | "--partition"
                | "--run-ignored" => parts.filters.push(arg),
                // The instrumented build has its own directory, and its output is not a result.
                "--target-dir"
                | "--timings"
                | "--future-incompat-report"
                | "--cargo-message-format"
                | "--cargo-quiet"
                | "--cargo-verbose"
                | "--list-type"
                | "--message-format"
                | "--message-format-version" => {}
                // A listing cannot tell which tests a rerun selects.
                "--rerun" | "--help" => return Err(name.into()),
                _ if is_reused_build(name) => return Err(name.into()),
                _ => parts.run.push(arg),
            }
        }
        Ok(parts)
    }

    pub fn check(&self) -> Result<(), String> {
        self.problem.clone().map_or(Ok(()), Err)
    }

    pub fn has(&self, name: &str) -> bool {
        self.known.iter().any(|(option, _)| *option == name)
    }

    pub fn values(self, name: &str) -> Vec<OsString> {
        let options = self.known.into_iter();
        options
            .filter(|(option, _)| *option == name)
            .filter_map(|(_, value)| value)
            .collect()
    }

    pub fn reused_build(&self) -> Option<&'static str> {
        let mut names = self.known.iter().map(|(name, _)| *name);
        names.find(|name| is_reused_build(name))
    }
}

fn is_reused_build(name: &str) -> bool {
    REUSED_BUILD.iter().any(|(reused, _)| *reused == name)
}

/// One argument, so that a value cannot look like an option.
fn joined(name: &str, value: Option<&OsString>) -> OsString {
    let mut arg = OsString::from(name);
    if let Some(value) = value {
        if name.starts_with("--") {
            arg.push("=");
        }
        arg.push(value);
    }
    arg
}

fn known(name: &[u8]) -> Option<Known> {
    let lists = [&READ[..], &WITHOUT_EFFECT, &REUSED_BUILD, &CARGO];
    let mut options = lists.into_iter().flatten();
    options
        .find(|(option, _)| option.as_bytes() == name)
        .copied()
}

fn os_string(bytes: &[u8]) -> OsString {
    OsStr::from_bytes(bytes).to_owned()
}
