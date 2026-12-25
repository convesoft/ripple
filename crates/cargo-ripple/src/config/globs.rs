//! Matches the globs of a path rule against changed paths.
//!
//! A glob that silently matches less than it says would lose tests. Three readings differ from
//! those of `globset`, which supplies the syntax:
//!
//! - Each brace alternative is a glob of its own. `globset` drops an empty one, and never matches
//!   a file with the `**` in `web/{**,x}`.
//! - `?` and a character class match one Unicode character. `globset` matches one byte.
//! - A glob that no [`SourcePath`] can match is an error, even as one alternative among others.

use globset::GlobBuilder;
use regex_automata::meta::Regex;
use regex_syntax::ParserBuilder;
use regex_syntax::hir::{Class, Hir, HirKind};
use serde_json::Value;

use crate::items::SourcePath;

/// Bounds the memory and time that nested braces can take.
const MAX_ALTERNATIVES: usize = 1000;

/// One glob without braces, for each combination of alternatives.
pub(super) type Alternatives = Vec<Hir>;

#[derive(Clone, Debug)]
pub(super) struct Globs(Regex);

impl Globs {
    pub(super) fn new(globs: &[Hir]) -> Result<Self, String> {
        Regex::builder()
            .build_many_from_hir(globs)
            .map(Self)
            .map_err(|error| format!("cannot be matched: {error}. Simplify it"))
    }

    // @mara implements REQ-INPUT-RULES
    pub(super) fn is_match(&self, path: &SourcePath) -> bool {
        // Each sequence of bytes that is not UTF-8 becomes one character, which wildcards match.
        let parts: Vec<_> = path
            .as_path()
            .iter()
            .map(|part| part.to_string_lossy())
            .collect();
        self.0.is_match(&parts.join("/"))
    }
}

/// Read one glob. An error reads on from the name of its field.
// @mara implements REQ-INPUT-RULES
pub(super) fn parse(value: &Value) -> Result<Alternatives, String> {
    let Some(text) = value.as_str() else {
        return Err(format!(
            "is {value}. Write a glob in quotes, such as `\"packages/**\"`"
        ));
    };
    // Report a syntax error in the glob as written. This also balances the braces.
    parse_plain(text)?;
    let plain = expand(text).map_err(|problem| format!("is `{text}`, {problem}"))?;
    plain
        .iter()
        .map(|glob| {
            let hir = parse_plain(glob)?;
            match useless(glob, &hir) {
                None => Ok(hir),
                Some(problem) if glob == text => Err(format!("is `{text}`, {problem}")),
                Some(problem) => Err(format!(
                    "is `{text}`, which includes `{glob}`, {problem}. Correct or remove that \
                     alternative"
                )),
            }
        })
        .collect()
}

/// Explain why a glob without braces selects nothing.
fn useless(glob: &str, hir: &Hir) -> Option<String> {
    if glob.starts_with('!') {
        return Some("but a rule cannot exclude paths. List the paths to include".into());
    }
    if matches_a_path(hir) {
        return None;
    }
    if let Some(directory) = glob.strip_suffix('/') {
        let below = format!("{directory}/**");
        if parse_plain(&below).is_ok_and(|hir| matches_a_path(&hir)) {
            return Some(format!(
                "which matches no file. Write `{below}` for everything below it"
            ));
        }
    }
    Some(
        "which matches no file. Write it relative to the repository root, or to the workspace \
         root without Git, and leave out `.`, `..`, and empty parts"
            .into(),
    )
}

/// Replace a glob with one for each combination of its brace alternatives.
fn expand(text: &str) -> Result<Vec<String>, String> {
    let mut pending = vec![text.to_owned()];
    let mut plain = Vec::new();
    while let Some(glob) = pending.pop() {
        let Some(cuts) = first_braces(&glob)? else {
            plain.push(glob);
            continue;
        };
        let (before, after) = (&glob[..cuts[0]], &glob[cuts[cuts.len() - 1] + 1..]);
        if plain.len() + pending.len() + cuts.len() - 1 > MAX_ALTERNATIVES {
            return Err(format!(
                "whose braces describe more than {MAX_ALTERNATIVES} globs. Split it into \
                 several globs or use a wildcard"
            ));
        }
        // In reverse, so that the first alternative is the next to expand.
        pending.extend(cuts.windows(2).rev().map(|cut| {
            let alternative = &glob[cut[0] + 1..cut[1]];
            format!("{before}{alternative}{after}")
        }));
    }
    Ok(plain)
}

/// The positions of the first outermost braces and the commas that divide their content.
fn first_braces(glob: &str) -> Result<Option<Vec<usize>>, String> {
    let mut cuts = Vec::new();
    let mut depth = 0;
    let mut chars = glob.char_indices();
    while let Some((at, char)) = chars.next() {
        match char {
            '\\' => {
                chars.next();
            }
            '[' => {
                // The first character belongs to the class, even if it is `]`.
                if let Some((_, '!' | '^')) = chars.next() {
                    chars.next();
                }
                let end = chars.find(|(_, char)| *char == ']');
                let class = &glob[at + 1..end.map_or(glob.len(), |(end, _)| end)];
                let name = class
                    .strip_suffix(':')
                    .and_then(|class| class.rsplit_once("[:"));
                if let Some((_, name)) = name {
                    return Err(format!(
                        "but `[:{name}:]` covers only ASCII. List the characters, such as \
                         `[a-zà-ÿ]`"
                    ));
                }
            }
            '{' => {
                depth += 1;
                if depth == 1 {
                    cuts.push(at);
                }
            }
            ',' if depth == 1 => cuts.push(at),
            '}' => {
                depth -= 1;
                if depth == 0 {
                    cuts.push(at);
                    return Ok(Some(cuts));
                }
            }
            _ => {}
        }
    }
    Ok(None)
}

fn parse_plain(glob: &str) -> Result<Hir, String> {
    let invalid =
        |error: String| format!("is not a valid glob: {error}. Correct the pattern `{glob}`");
    let parsed = GlobBuilder::new(glob)
        .backslash_escape(true)
        .build()
        .map_err(|error| invalid(error.to_string()))?;
    let regex = unicode_regex(parsed.regex())
        .ok_or_else(|| invalid(format!("unexpected expression `{}`", parsed.regex())))?;
    ParserBuilder::new()
        .dot_matches_new_line(true)
        .build()
        .parse(&regex)
        .map_err(|error| invalid(error.to_string()))
}

/// Turn the byte expression of a glob into one over characters. `globset` writes each byte
/// outside ASCII as `\xNN`, so the bytes of a character are always next to each other.
fn unicode_regex(regex: &str) -> Option<String> {
    let mut rest = regex.strip_prefix("(?-u)")?.as_bytes();
    let mut bytes = Vec::new();
    while let [first, after @ ..] = rest {
        rest = after;
        match (first, after) {
            (b'\\', [b'x', high, low, after @ ..]) => {
                let digit = |digit: &u8| char::from(*digit).to_digit(16);
                bytes.push(u8::try_from(digit(high)? * 16 + digit(low)?).ok()?);
                rest = after;
            }
            (b'\\', [escaped, after @ ..]) => {
                bytes.extend([b'\\', *escaped]);
                rest = after;
            }
            _ => bytes.push(*first),
        }
    }
    String::from_utf8(bytes).ok()
}

/// What the current part of a path holds so far. A set of these is a bit mask.
const EMPTY: u8 = 1;
const DOT: u8 = 2;
const DOT_DOT: u8 = 4;
const NAME: u8 = 8;

/// Whether the glob matches any path that [`SourcePath::new`] leaves as it is.
fn matches_a_path(glob: &Hir) -> bool {
    advance(glob, EMPTY) & NAME != 0
}

/// Follow every text that the expression matches from any of the states.
fn advance(glob: &Hir, states: u8) -> u8 {
    match glob.kind() {
        HirKind::Empty | HirKind::Look(_) => states,
        HirKind::Literal(literal) => literal.0.iter().fold(states, |states, byte| {
            // Any byte outside ASCII is part of a name.
            advance_char(states, char::from(*byte))
        }),
        HirKind::Class(Class::Unicode(class)) => {
            let ranges = class.ranges().iter();
            let ranges = ranges.map(|range| range.start()..=range.end());
            let special = ['/', '.', '\0'];
            let mut chars: Vec<_> = special
                .into_iter()
                .filter(|char| ranges.clone().any(|range| range.contains(char)))
                .collect();
            // Every other character has the same effect, so one is enough.
            chars.extend(ranges.flatten().find(|char| !special.contains(char)));
            chars
                .into_iter()
                .fold(0, |after, char| after | advance_char(states, char))
        }
        // The expressions have no classes of bytes. Assume that one could match.
        HirKind::Class(Class::Bytes(_)) => EMPTY | DOT | DOT_DOT | NAME,
        HirKind::Repetition(repeat) => {
            let required = (0..repeat.min).fold(states, |states, _| advance(&repeat.sub, states));
            // Each useful round adds one of the four states.
            let optional = repeat.max.map_or(4, |max| (max - repeat.min).min(4));
            (0..optional).fold(required, |states, _| states | advance(&repeat.sub, states))
        }
        HirKind::Capture(capture) => advance(&capture.sub, states),
        HirKind::Concat(parts) => parts
            .iter()
            .fold(states, |states, part| advance(part, states)),
        HirKind::Alternation(parts) => parts
            .iter()
            .fold(0, |after, part| after | advance(part, states)),
    }
}

fn advance_char(states: u8, char: char) -> u8 {
    let next = |from: u8, to: u8| if states & from != 0 { to } else { 0 };
    match char {
        '\0' => 0,
        '/' => next(NAME, EMPTY),
        '.' => next(EMPTY, DOT) | next(DOT, DOT_DOT) | next(DOT_DOT | NAME, NAME),
        _ => next(EMPTY | DOT | DOT_DOT | NAME, NAME),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every text of at most `length` parts.
    fn texts(parts: &[&str], length: usize) -> Vec<String> {
        let mut texts = vec![String::new()];
        let mut start = 0;
        for _ in 0..length {
            let end = texts.len();
            for index in start..end {
                let text = texts[index].clone();
                texts.extend(parts.iter().map(|part| format!("{text}{part}")));
            }
            start = end;
        }
        texts
    }

    // @mara verifies REQ-INPUT-RULES
    #[test]
    fn a_glob_is_accepted_exactly_when_it_matches_a_normalized_path() {
        let paths: Vec<_> = texts(&["a", "é", ".", "/"], 5)
            .into_iter()
            .filter_map(|text| {
                let path = SourcePath::new(&text)?;
                (path.as_path().as_os_str() == text.as_str()).then_some(path)
            })
            .collect();
        let parts = ["a", ".", "/", "*", "**", "?", "[./]", "[!a]", r"\."];
        let mut accepted = 0;
        for glob in texts(&parts, 4) {
            let useful = match parse(&Value::from(glob.as_str())) {
                Ok(hirs) => {
                    accepted += 1;
                    let globs = Globs::new(&hirs).unwrap();
                    paths.iter().any(|path| globs.is_match(path))
                }
                Err(_) => {
                    let globs = Globs::new(&[parse_plain(&glob).unwrap()]).unwrap();
                    !paths.iter().any(|path| globs.is_match(path))
                }
            };
            assert!(useful, "{glob}");
        }
        assert!(accepted > 1000, "{accepted}");
    }
}
