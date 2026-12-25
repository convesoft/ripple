//! Matches the path patterns of a rule against changed paths.
//!
//! A pattern is a path relative to the reported root, with `/` between its components.
//!
//! - `*` matches any run of characters, including none and including `/`, as in cargo-affected.
//! - `**` is always a whole component. It matches any number of components, including none, so
//!   `web/**` also matches a file or link named `web`.
//! - `?`, `[`, `]`, `{`, `}` and `\` are errors. Other glob languages give them a meaning.
//! - Every other character stands for itself. Paths are compared as bytes, without decoding.

use std::os::unix::ffi::OsStrExt;

use serde_json::Value;

use crate::items::SourcePath;

#[derive(Clone, Debug)]
pub(super) struct Pattern(String);

impl Pattern {
    /// An error reads on from the name of its field.
    // @mara implements REQ-INPUT-RULES
    pub(super) fn parse(value: &Value) -> Result<Self, String> {
        let Some(text) = value.as_str() else {
            return Err(format!(
                "is {value}. Write a path pattern in quotes, such as `\"packages/**\"`"
            ));
        };
        let root = "the repository root, or from the workspace root without Git";
        if text.is_empty() {
            return Err(format!("is empty. Write a path from {root}"));
        }
        if let Some(char) = text.chars().find(|char| r"?[]{}\".contains(*char)) {
            return Err(format!(
                "is `{text}`, but a path pattern cannot contain `{char}`. List each path as its \
                 own entry of `paths`, or use `*`"
            ));
        }
        for component in text.split('/') {
            let problem = match component {
                "" => "an empty component. Remove any `/` at the start, write one `/` between \
                       components, and end a directory with `/**`"
                    .into(),
                "." | ".." => format!("the component `{component}`. Write the path from {root}"),
                "**" => continue,
                _ if component.contains("**") => format!(
                    "the component `{component}`. Write `**` as a whole component, or use `*`"
                ),
                _ => continue,
            };
            return Err(format!("is `{text}`, which has {problem}"));
        }
        Ok(Self(text.into()))
    }

    // @mara implements REQ-INPUT-RULES
    pub(super) fn is_match(&self, path: &SourcePath) -> bool {
        // Read each component with the `/` before it, so that `**` can match nothing at all.
        let path = [b"/", path.as_path().as_os_str().as_bytes()].concat();
        // Whether the pattern so far matches the first `i` bytes of the path.
        let mut matched = vec![false; path.len() + 1];
        matched[0] = true;
        for component in self.0.split('/') {
            if component == "**" {
                // The next component starts with `/`, so an end inside a name leads nowhere.
                if let Some(slash) = (0..path.len()).find(|&i| matched[i] && path[i] == b'/') {
                    matched[slash + 1..].fill(true);
                }
                continue;
            }
            for byte in b"/".iter().chain(component.as_bytes()) {
                if *byte == b'*' {
                    if let Some(first) = matched.iter().position(|matched| *matched) {
                        matched[first..].fill(true);
                    }
                } else {
                    for i in (0..path.len()).rev() {
                        matched[i + 1] = matched[i] && path[i] == *byte;
                    }
                    matched[0] = false;
                }
            }
        }
        matched[path.len()]
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::path::Path;

    use super::super::Configuration;
    use super::*;

    /// Every text of at most `length` parts.
    fn texts(parts: &[&[u8]], length: usize) -> Vec<Vec<u8>> {
        let mut texts = vec![Vec::new()];
        let mut start = 0;
        for _ in 0..length {
            let end = texts.len();
            for index in start..end {
                let text = texts[index].clone();
                texts.extend(parts.iter().map(|part| [&text, *part].concat()));
            }
            start = end;
        }
        texts
    }

    /// The syntax as the module describes it. Whole components are divided between the components
    /// of the pattern in every possible way.
    fn describes(pattern: &[&[u8]], path: &[&[u8]]) -> bool {
        match pattern {
            [] => path.is_empty(),
            [b"**", rest @ ..] => (0..=path.len()).any(|taken| describes(rest, &path[taken..])),
            // `*` matches `/`, so one component of the pattern can cover several of the path.
            [first, rest @ ..] => (1..=path.len()).any(|taken| {
                describes(rest, &path[taken..]) && describes_run(first, &path[..taken].join(&b'/'))
            }),
        }
    }

    fn describes_run(pattern: &[u8], text: &[u8]) -> bool {
        match pattern {
            [] => text.is_empty(),
            [b'*', rest @ ..] => (0..=text.len()).any(|taken| describes_run(rest, &text[taken..])),
            [first, rest @ ..] => text.first() == Some(first) && describes_run(rest, &text[1..]),
        }
    }

    // @mara verifies REQ-INPUT-RULES
    #[test]
    fn a_pattern_matches_exactly_the_paths_that_its_syntax_describes() {
        // `\xc3` alone is not UTF-8. It is also the first byte of `é`.
        let paths: Vec<_> = texts(&[b"a", "é".as_bytes(), b"/", b"\xc3"], 5)
            .into_iter()
            .filter(|path| {
                path.split(|byte| *byte == b'/')
                    .all(|name| !name.is_empty())
            })
            .map(|path| (SourcePath::new(OsStr::from_bytes(&path)).unwrap(), path))
            .collect();
        let paths: Vec<_> = paths
            .iter()
            .map(|(path, bytes)| (path, bytes.split(|b| *b == b'/').collect::<Vec<_>>()))
            .collect();
        let mut accepted = 0;
        for text in texts(&[b"a", "é".as_bytes(), b"/", b"*", b"**"], 5) {
            let components: Vec<_> = text.split(|byte| *byte == b'/').collect();
            let valid = components.iter().all(|component| {
                let doubled = component.windows(2).any(|pair| pair == b"**");
                !component.is_empty() && (!doubled || component.len() == 2)
            });
            let text = str::from_utf8(&text).unwrap();
            let pattern = Pattern::parse(&text.into());
            assert_eq!(pattern.is_ok(), valid, "{text}");
            let Ok(pattern) = pattern else { continue };
            accepted += 1;
            for (path, names) in &paths {
                let expected = describes(&components, names);
                assert_eq!(pattern.is_match(path), expected, "{text} {path:?}");
            }
        }
        assert!(accepted > 500 && paths.len() > 500, "{accepted}");
    }

    // @mara verifies REQ-INPUT-RULES
    #[test]
    fn the_rules_of_mara_match_the_paths_they_list() {
        // From Mara's `Cargo.toml`, with `affected` and `globs` renamed and the version added.
        let manifest = r#"
[workspace.metadata.ripple]
version = 1

[[workspace.metadata.ripple.rule]]
paths = [
    "crates/mara-engine/src/**",
    "crates/mara/src/**",
    "crates/mara-node/**",
    "crates/mara-wasm/**",
    "crates/mara/tests/hosts/**",
    "packages/mara-browser/**",
    "packages/mara-npm/**",
    # The scripts and patches that build Soufflé, the browser's module among them.
    "scripts/*souffle*",
]
filterset = "binary_id(=mara::hosts)"

[[workspace.metadata.ripple.rule]]
paths = ["crates/mara-engine/src/**", "crates/mara/src/**"]
filterset = "(binary_id(=mara::programs) & test(/^interrupt::/)) | (binary_id(=mara::daemon) & test(/killed|ends_before_it_answers|stale_socket/))"
"#;
        let manifest: Value = toml::from_str(manifest).unwrap();
        let table = &manifest["workspace"]["metadata"]["ripple"];
        let name = "workspace.metadata.ripple";
        let rules = Configuration::parse(Path::new("Cargo.toml"), name, table)
            .unwrap()
            .rules;
        let cases: [(&str, &[usize]); 13] = [
            ("crates/mara-engine/src/lib.rs", &[0, 1]),
            ("crates/mara/src/daemon/socket.rs", &[0, 1]),
            ("crates/mara-node/Cargo.toml", &[0]),
            ("crates/mara-wasm/src/lib.rs", &[0]),
            ("crates/mara/tests/hosts/main.rs", &[0]),
            ("packages/mara-browser/index.js", &[0]),
            ("packages/mara-npm/bin/mara.js", &[0]),
            ("scripts/build-souffle.sh", &[0]),
            ("scripts/patches/souffle-wasm.patch", &[0]),
            ("crates/mara/tests/daemon.rs", &[]),
            ("crates/mara-engine/Cargo.toml", &[]),
            ("scripts/release.sh", &[]),
            ("docs/crates/mara/src/lib.rs", &[]),
        ];
        assert_eq!(rules.len(), 2);
        for (path, expected) in cases {
            let changed = SourcePath::new(path).unwrap();
            let matching: Vec<_> = (0..rules.len())
                .filter(|rule| rules[*rule].paths.iter().any(|p| p.is_match(&changed)))
                .collect();
            assert_eq!(matching, expected, "{path}");
        }
    }
}
