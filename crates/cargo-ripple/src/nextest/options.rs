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

const SHORT: [(u8, &str); 10] = [
    (b'E', "--filterset"),
    (b'F', "--features"),
    (b'P', "--profile"),
    (b'R', "--rerun"),
    (b'T', "--message-format"),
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
    pub other: Vec<Other>,
}

/// An option that Ripple does not know.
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
                options.known.push((name, value));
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
                options.known.push((name, value));
                if takes_value || rest.is_empty() {
                    break;
                }
                cluster = rest;
            }
        }
        options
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
        names.find(|name| REUSED_BUILD.iter().any(|(reused, _)| reused == name))
    }
}

fn known(name: &[u8]) -> Option<Known> {
    let lists = [&READ[..], &WITHOUT_EFFECT, &REUSED_BUILD];
    let mut options = lists.into_iter().flatten();
    options
        .find(|(option, _)| option.as_bytes() == name)
        .copied()
}

fn os_string(bytes: &[u8]) -> OsString {
    OsStr::from_bytes(bytes).to_owned()
}
