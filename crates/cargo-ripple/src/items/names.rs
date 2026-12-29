//! Names whose meaning in one Rust file depends on the other files of the workspace.

use std::{collections::BTreeSet, str};

use proc_macro2::{Ident, TokenStream, TokenTree};
use syn::ext::IdentExt;
use syn::visit::{self, Visit};
use syn::{Attribute, Signature};

use super::rust::{can_apply, is_attribute};

/// The functions of a workspace that can report where they are called. Ripple compares names, not
/// what they resolve to, so anything else of the same name counts too.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct WorkspaceNames {
    /// Functions and methods with the attribute `track_caller`, and the names that imports give
    /// them.
    functions: BTreeSet<String>,
    /// Those that can take `self`. Only they can follow a dot.
    methods: BTreeSet<String>,
}

impl WorkspaceNames {
    /// Read the names from every Rust file. A file that does not split into tokens has none.
    // @mara implements ADR-ITEM-HASHES
    pub fn of<'a>(files: impl Iterator<Item = &'a [u8]> + Clone) -> Self {
        let files = files.filter_map(|bytes| str::from_utf8(bytes).ok());
        let mut names = Self::default();
        for text in files.clone().filter(|text| has_word(text, "track_caller")) {
            match syn::parse_file(text) {
                Ok(file) => names.visit_file(&file),
                Err(_) => names.visit_token_stream(&tokens(text)),
            }
        }
        if names.functions.is_empty() {
            return names;
        }
        let mut renames = Vec::new();
        for text in files.filter(|text| has_word(text, "as")) {
            find_renames(tokens(text), false, &mut renames);
        }
        // An import can rename what another one renamed.
        loop {
            let known = names.functions.len();
            for (from, to) in &renames {
                if names.functions.contains(from) {
                    names.functions.insert(to.clone());
                }
            }
            if names.functions.len() == known {
                return names;
            }
        }
    }

    /// Whether the visited code calls, passes on, or defines a function that can report the
    /// position of its caller.
    pub(super) fn reports_caller(&self, visit: impl FnOnce(&mut Uses)) -> bool {
        let mut uses = Uses {
            names: self,
            found: false,
        };
        if !self.functions.is_empty() {
            visit(&mut uses);
        }
        uses.found
    }

    /// The attributes include those at the start of the body.
    fn declaration(&mut self, attributes: &[Attribute], signature: &Signature) {
        if attributes
            .iter()
            .any(|attribute| can_apply(&attribute.meta, "track_caller"))
        {
            let name = name(&signature.ident);
            if signature.receiver().is_some() {
                self.methods.insert(name.clone());
            }
            self.functions.insert(name);
        }
    }
}

/// Finds the declarations with the attribute.
impl<'ast> Visit<'ast> for WorkspaceNames {
    fn visit_item_fn(&mut self, function: &'ast syn::ItemFn) {
        self.declaration(&function.attrs, &function.sig);
        visit::visit_item_fn(self, function);
    }

    fn visit_impl_item_fn(&mut self, method: &'ast syn::ImplItemFn) {
        self.declaration(&method.attrs, &method.sig);
        visit::visit_impl_item_fn(self, method);
    }

    fn visit_trait_item_fn(&mut self, method: &'ast syn::TraitItemFn) {
        self.declaration(&method.attrs, &method.sig);
        visit::visit_trait_item_fn(self, method);
    }

    fn visit_foreign_item_fn(&mut self, function: &'ast syn::ForeignItemFn) {
        self.declaration(&function.attrs, &function.sig);
        visit::visit_foreign_item_fn(self, function);
    }

    /// In a macro, or in code that the parser does not know, the attribute marks every function,
    /// and any of them can be a method.
    fn visit_token_stream(&mut self, tokens: &'ast TokenStream) {
        let mut functions = BTreeSet::new();
        if find_functions(tokens.clone(), &mut functions) {
            self.methods.extend(functions.iter().cloned());
            self.functions.extend(functions);
        }
    }
}

/// Collects the functions that the tokens declare. Returns whether one has the attribute.
fn find_functions(tokens: TokenStream, functions: &mut BTreeSet<String>) -> bool {
    let tokens: Vec<_> = tokens.into_iter().collect();
    let mut marked = false;
    for (index, token) in tokens.iter().enumerate() {
        match (token, tokens.get(index + 1)) {
            // The type `fn()` has no name.
            (TokenTree::Ident(word), Some(TokenTree::Ident(function))) if word == "fn" => {
                functions.insert(name(function));
            }
            (TokenTree::Group(group), _) if is_attribute(&tokens[..index], group) => {
                marked |= syn::parse2(group.stream())
                    .is_ok_and(|attribute| can_apply(&attribute, "track_caller"));
            }
            (TokenTree::Group(group), _) => marked |= find_functions(group.stream(), functions),
            _ => {}
        }
    }
    marked
}

/// Collects what `use a as b` renames, also in a macro.
fn find_renames(tokens: TokenStream, mut in_import: bool, renames: &mut Vec<(String, String)>) {
    let tokens: Vec<_> = tokens.into_iter().collect();
    for (index, token) in tokens.iter().enumerate() {
        match token {
            // `use<..>` in a type lists what it captures.
            TokenTree::Ident(word) if word == "use" => {
                in_import = !is_punct(tokens.get(index + 1), '<');
            }
            TokenTree::Punct(end) if end.as_char() == ';' => in_import = false,
            TokenTree::Group(group) => find_renames(group.stream(), in_import, renames),
            _ => {}
        }
        if in_import
            && let [
                TokenTree::Ident(from),
                TokenTree::Ident(word),
                TokenTree::Ident(to),
                ..,
            ] = &tokens[index..]
            && word == "as"
            && to != "_"
        {
            renames.push((name(from), name(to)));
        }
    }
}

/// Finds code that uses a function with the attribute. A variable of the same name counts too.
/// Whether it hides the function depends on scopes, imports, and conditions, and a wrong answer
/// would leave out a test.
pub(super) struct Uses<'a> {
    names: &'a WorkspaceNames,
    found: bool,
}

impl<'ast> Visit<'ast> for Uses<'_> {
    /// Ripple treats an attribute that can run code apart.
    fn visit_attribute(&mut self, _: &'ast Attribute) {}

    fn visit_expr_path(&mut self, expression: &'ast syn::ExprPath) {
        let last = expression.path.segments.last();
        self.found |= last.is_some_and(|last| self.names.functions.contains(&name(&last.ident)));
        visit::visit_expr_path(self, expression);
    }

    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        self.found |= self.names.methods.contains(&name(&call.method));
        visit::visit_expr_method_call(self, call);
    }

    /// A function pointer reports the definition.
    fn visit_signature(&mut self, signature: &'ast Signature) {
        self.found |= self.names.functions.contains(&name(&signature.ident));
        visit::visit_signature(self, signature);
    }

    /// The tokens of a macro, or of code that the parser does not know.
    fn visit_token_stream(&mut self, tokens: &'ast TokenStream) {
        let tokens: Vec<_> = tokens.clone().into_iter().collect();
        for (index, token) in tokens.iter().enumerate() {
            match token {
                TokenTree::Ident(ident) => {
                    let mut before = tokens[..index].iter().rev();
                    // Two dots are a range.
                    let after_dot = is_punct(before.next(), '.') && !is_punct(before.next(), '.');
                    let names = if after_dot {
                        &self.names.methods
                    } else {
                        &self.names.functions
                    };
                    self.found |= names.contains(&name(ident));
                }
                TokenTree::Group(group) => self.visit_token_stream(&group.stream()),
                _ => {}
            }
        }
    }
}

/// Whether the text holds this word, also in a comment or a string.
fn has_word(text: &str, word: &str) -> bool {
    text.split(|c: char| c != '_' && !c.is_alphanumeric())
        .any(|part| part == word)
}

fn tokens(text: &str) -> TokenStream {
    // The first line of a script is no Rust, and can start a comment or a string. An inner
    // attribute starts with the same characters.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let script = text
        .strip_prefix("#!")
        .is_some_and(|rest| !rest.trim_start().starts_with('['));
    let rust = if script {
        text.split_once('\n').map_or("", |(_, rest)| rest)
    } else {
        text
    };
    rust.parse().unwrap_or_default()
}

/// The name without the prefix of a raw identifier. The compiler normalizes other letters than
/// those of ASCII, so all names with one count as the same.
fn name(ident: &Ident) -> String {
    // The Kelvin sign is the only letter that becomes one of ASCII.
    let name = ident.unraw().to_string().replace('\u{212a}', "K");
    if name.is_ascii() {
        name
    } else {
        "\u{fffd}".into()
    }
}

fn is_punct(token: Option<&TokenTree>, expected: char) -> bool {
    matches!(token, Some(TokenTree::Punct(punct)) if punct.as_char() == expected)
}
