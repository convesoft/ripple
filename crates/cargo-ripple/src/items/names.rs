//! Names whose meaning in one Rust file depends on the other files of the workspace.

use std::collections::BTreeSet;
use std::str;

use proc_macro2::{Delimiter, Ident, TokenStream, TokenTree};

use super::rust::is_attribute;

/// What the Rust files of a workspace say about names that any of them can use. Ripple compares
/// names, not what they resolve to, so another item of the same name counts too.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct WorkspaceNames {
    track_caller: Marked,
}

/// Functions and methods with one attribute.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct Marked {
    /// All of them, and the names that imports give them.
    functions: BTreeSet<String>,
    /// Those that take `self`. Only they can follow a dot.
    methods: BTreeSet<String>,
}

impl WorkspaceNames {
    /// Read the names from every Rust file. A file that does not split into tokens has none.
    // @mara implements ADR-ITEM-HASHES
    pub fn of<'a>(files: impl Iterator<Item = &'a [u8]> + Clone) -> Self {
        // Most files need no second look at their tokens, and many workspaces have no such name.
        let texts = files.filter_map(|bytes| str::from_utf8(bytes).ok());
        let mut track_caller = Marked::default();
        for text in texts.clone().filter(|text| text.contains("track_caller")) {
            find_functions(tokens(text), &mut track_caller);
        }
        if track_caller.functions.is_empty() {
            return Self::default();
        }
        let mut renames = Vec::new();
        for text in texts.filter(|text| text.split_whitespace().any(|word| word == "as")) {
            find_renames(tokens(text), false, &mut renames);
        }
        // An import can rename what another one renamed.
        let functions = &mut track_caller.functions;
        loop {
            let known = functions.len();
            for (from, to) in &renames {
                if functions.contains(from) {
                    functions.insert(to.clone());
                }
            }
            if functions.len() == known {
                return Self { track_caller };
            }
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.track_caller.functions.is_empty()
    }

    /// Whether this code calls, passes on, or defines a function that can report the position of
    /// its caller. `variables` holds the names that the code gives to variables. Such a name stands
    /// for the function only where it is called.
    pub(super) fn reports_caller(&self, code: TokenStream, variables: &BTreeSet<String>) -> bool {
        let code: Vec<_> = code.into_iter().collect();
        code.iter().enumerate().any(|(index, token)| match token {
            TokenTree::Ident(ident) => {
                let name = name(ident);
                self.track_caller.functions.contains(&name) && {
                    let is_method = self.track_caller.methods.contains(&name);
                    match usage(&code[..index], &code[index + 1..]) {
                        Usage::Call => true,
                        Usage::MethodCall => is_method,
                        Usage::Value => !variables.contains(&name),
                        Usage::Other => false,
                    }
                }
            }
            TokenTree::Group(group) => self.reports_caller(group.stream(), variables),
            _ => false,
        })
    }
}

/// How code uses a name.
enum Usage {
    /// `name(..)` or `name::<..>(..)`, also at the end of a path.
    Call,
    /// The same after a dot.
    MethodCall,
    /// By itself or at the end of a path.
    Value,
    /// A field, or a part of a path before its end.
    Other,
}

fn usage(before: &[TokenTree], after: &[TokenTree]) -> Usage {
    let is = |token: Option<&TokenTree>, expected| matches!(token, Some(TokenTree::Punct(punct)) if punct.as_char() == expected);
    let mut before = before.iter().rev();
    // Two dots are a range.
    let after_dot = is(before.next(), '.') && !is(before.next(), '.');
    let is_path = is(after.first(), ':') && is(after.get(1), ':');
    let is_call = matches!(after.first(), Some(TokenTree::Group(group)) if group.delimiter() == Delimiter::Parenthesis)
        || is_path && is(after.get(2), '<');
    match (is_call, after_dot) {
        (true, true) => Usage::MethodCall,
        (true, false) => Usage::Call,
        (false, false) if !is(after.first(), ':') => Usage::Value,
        _ => Usage::Other,
    }
}

/// The parser of tokens knows no shebang.
fn tokens(text: &str) -> TokenStream {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let text = match text.strip_prefix("#!") {
        Some(rest) if !rest.trim_start().starts_with('[') => {
            rest.split_once('\n').map_or("", |(_, rest)| rest)
        }
        _ => text,
    };
    text.parse().unwrap_or_default()
}

/// Without the prefix of a raw identifier.
pub(super) fn name(ident: &Ident) -> String {
    let name = ident.to_string();
    name.strip_prefix("r#").map(str::to_owned).unwrap_or(name)
}

/// Find each function after an attribute that holds `track_caller`, as `cfg_attr` can, or with
/// such an attribute at the start of its body. This also reads functions inside of others, methods
/// without a body, and the templates of macros.
fn find_functions(tokens: TokenStream, found: &mut Marked) {
    let tokens: Vec<_> = tokens.into_iter().collect();
    let mut attributed = false;
    let mut function = None;
    for (index, token) in tokens.iter().enumerate() {
        match token {
            TokenTree::Ident(ident) if ident == "fn" => {
                function = match tokens.get(index + 1) {
                    Some(TokenTree::Ident(ident)) => {
                        Some((name(ident), takes_self(&tokens[index..])))
                    }
                    _ => None,
                };
                if attributed {
                    found.add(function.clone());
                }
                attributed = false;
            }
            TokenTree::Group(group) if is_attribute(&tokens[..index], group) => {
                attributed |= holds_track_caller(group.stream());
            }
            TokenTree::Group(group) => {
                if group.delimiter() == Delimiter::Brace && starts_with_track_caller(group.stream())
                {
                    found.add(function.take());
                }
                find_functions(group.stream(), found);
            }
            _ => {}
        }
    }
}

impl Marked {
    fn add(&mut self, function: Option<(String, bool)>) {
        if let Some((name, takes_self)) = function {
            if takes_self {
                self.methods.insert(name.clone());
            }
            self.functions.insert(name);
        }
    }
}

/// Whether the function at the start of these tokens has a receiver.
fn takes_self(function: &[TokenTree]) -> bool {
    let signature = function.iter().take_while(|token| match token {
        TokenTree::Punct(punct) => punct.as_char() != ';',
        TokenTree::Group(group) => group.delimiter() != Delimiter::Brace,
        _ => true,
    });
    // A bound such as `F: Fn(u8)` can come before the arguments.
    signature.into_iter().any(|token| match token {
        TokenTree::Group(group) => {
            let mut arguments = group.stream().into_iter();
            arguments.any(|token| matches!(token, TokenTree::Ident(ident) if ident == "self"))
        }
        _ => false,
    })
}

fn holds_track_caller(attribute: TokenStream) -> bool {
    attribute.into_iter().any(|token| match token {
        TokenTree::Ident(ident) => name(&ident) == "track_caller",
        TokenTree::Group(group) => holds_track_caller(group.stream()),
        _ => false,
    })
}

/// Whether one of the inner attributes, such as `#![track_caller]`, holds the name.
fn starts_with_track_caller(body: TokenStream) -> bool {
    let body: Vec<_> = body.into_iter().collect();
    let (chunks, _) = body.as_chunks::<3>();
    let mut attributes = chunks.iter().map_while(|chunk| match chunk {
        [
            TokenTree::Punct(hash),
            TokenTree::Punct(bang),
            TokenTree::Group(group),
        ] if hash.as_char() == '#' && bang.as_char() == '!' => Some(group.stream()),
        _ => None,
    });
    attributes.any(holds_track_caller)
}

/// Find each `a as b` in an import.
fn find_renames(tokens: TokenStream, mut in_import: bool, found: &mut Vec<(String, String)>) {
    let tokens: Vec<_> = tokens.into_iter().collect();
    for (index, token) in tokens.iter().enumerate() {
        match (token, tokens.get(index + 1), tokens.get(index + 2)) {
            // `use<..>` in a type lists what it captures.
            (TokenTree::Ident(ident), next, _) if ident == "use" => {
                in_import = !matches!(next, Some(TokenTree::Punct(next)) if next.as_char() == '<');
            }
            (TokenTree::Ident(from), Some(TokenTree::Ident(word)), Some(TokenTree::Ident(to)))
                if in_import && word == "as" && to != "_" =>
            {
                found.push((name(from), name(to)))
            }
            (TokenTree::Punct(end), ..) if end.as_char() == ';' => in_import = false,
            (TokenTree::Group(group), ..) => find_renames(group.stream(), in_import, found),
            _ => {}
        }
    }
}
