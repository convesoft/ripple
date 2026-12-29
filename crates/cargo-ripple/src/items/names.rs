//! Names whose meaning in one Rust file depends on the other files of the workspace.

use std::collections::BTreeSet;
use std::{mem, str};

use proc_macro2::{Delimiter, Ident, TokenStream, TokenTree};
use quote::ToTokens;
use syn::visit::{self, Visit};
use syn::{Attribute, Expr, Item, Signature, Stmt};
use unicode_normalization::UnicodeNormalization;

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
    /// Those that can take `self`. Only they can follow a dot.
    methods: BTreeSet<String>,
}

impl WorkspaceNames {
    /// Read the names from every Rust file. A file that does not split into tokens has none.
    // @mara implements ADR-ITEM-HASHES
    pub fn of<'a>(files: impl Iterator<Item = &'a [u8]> + Clone) -> Self {
        // Most files need no second parse, and many workspaces have no such name.
        let files = files.filter_map(|bytes| str::from_utf8(bytes).ok());
        let mut found = Declarations::default();
        for text in files.clone().filter(|text| has_word(text, "track_caller")) {
            found.file(text);
        }
        let mut track_caller = mem::take(&mut found.track_caller);
        if track_caller.functions.is_empty() {
            return Self::default();
        }
        for text in files.filter(|text| has_word(text, "as")) {
            found.file(text);
        }
        // An import can rename what another one renamed.
        let functions = &mut track_caller.functions;
        loop {
            let known = functions.len();
            for (from, to) in &found.renames {
                if functions.contains(from) {
                    functions.insert(to.clone());
                }
            }
            if functions.len() == known {
                return Self { track_caller };
            }
        }
    }

    /// Whether the visited code calls, passes on, or defines a function that can report the
    /// position of its caller.
    pub(super) fn reports_caller(&self, visit: impl FnOnce(&mut Uses)) -> bool {
        let mut uses = Uses {
            names: &self.track_caller,
            variables: Vec::new(),
            found: false,
        };
        if !self.track_caller.functions.is_empty() {
            visit(&mut uses);
        }
        uses.found
    }
}

/// Whether the text holds this word, also in a comment or a string.
fn has_word(text: &str, word: &str) -> bool {
    text.split(|c: char| c != '_' && !c.is_alphanumeric())
        .any(|part| part == word)
}

/// As the compiler compares it: normalized, and without the prefix of a raw identifier.
fn name(ident: &Ident) -> String {
    let name = ident.to_string();
    name.strip_prefix("r#").unwrap_or(&name).nfc().collect()
}

fn is_punct(token: Option<&TokenTree>, expected: char) -> bool {
    matches!(token, Some(TokenTree::Punct(punct)) if punct.as_char() == expected)
}

fn holds(tokens: TokenStream, words: &[&str]) -> bool {
    tokens.into_iter().any(|token| match token {
        TokenTree::Ident(ident) => words.contains(&name(&ident).as_str()),
        TokenTree::Group(group) => holds(group.stream(), words),
        _ => false,
    })
}

/// Finds the functions with the attribute `track_caller`, which `cfg_attr` can hold, and the
/// imports that rename something.
#[derive(Default)]
struct Declarations {
    track_caller: Marked,
    renames: Vec<(String, String)>,
}

impl Declarations {
    fn file(&mut self, text: &str) {
        if let Ok(file) = syn::parse_file(text) {
            return self.visit_file(&file);
        }
        // Without its first line, a script can still split into tokens.
        let rest = || text.split_once('\n').map_or("", |(_, rest)| rest);
        let tokens = text.parse().or_else(|_| rest().parse());
        self.scan(tokens.unwrap_or_default(), false);
    }

    /// The attributes include those at the start of the body.
    fn function(&mut self, attributes: &[Attribute], signature: &Signature) {
        let marks = |attribute: &Attribute| holds(attribute.meta.to_token_stream(), TRACK_CALLER);
        if attributes.iter().any(marks) {
            self.mark(name(&signature.ident), signature.receiver().is_some());
        }
    }

    fn mark(&mut self, name: String, can_take_self: bool) {
        if can_take_self {
            self.track_caller.methods.insert(name.clone());
        }
        self.track_caller.functions.insert(name);
    }

    fn rename(&mut self, from: &Ident, to: &Ident) {
        if to != "_" {
            self.renames.push((name(from), name(to)));
        }
    }

    /// Read the tokens of a macro, or of code that the parser does not know. Any marked function in
    /// them can be a method. Returns whether they mark the function whose body they are.
    fn scan(&mut self, tokens: TokenStream, mut in_import: bool) -> bool {
        let tokens: Vec<_> = tokens.into_iter().collect();
        let (mut function, mut marks_next, mut marks_outer) = (None, false, false);
        for (index, token) in tokens.iter().enumerate() {
            match (token, tokens.get(index + 1), tokens.get(index + 2)) {
                // The type `fn()` has no name.
                (TokenTree::Ident(word), Some(TokenTree::Ident(ident)), _) if word == "fn" => {
                    function = Some(ident);
                    if mem::take(&mut marks_next) {
                        self.mark(name(ident), true);
                    }
                }
                // `use<..>` in a type lists what it captures.
                (TokenTree::Ident(word), next, _) if word == "use" => {
                    in_import = !is_punct(next, '<');
                }
                (
                    TokenTree::Ident(from),
                    Some(TokenTree::Ident(word)),
                    Some(TokenTree::Ident(to)),
                ) if in_import && word == "as" => {
                    self.rename(from, to);
                }
                (TokenTree::Punct(end), ..) if end.as_char() == ';' => in_import = false,
                (TokenTree::Group(group), ..) if is_attribute(&tokens[..index], group) => {
                    let marks = holds(group.stream(), TRACK_CALLER);
                    if is_punct(tokens.get(index - 1), '!') {
                        marks_outer |= marks;
                    } else {
                        marks_next |= marks;
                    }
                }
                (TokenTree::Group(group), ..) => {
                    if self.scan(group.stream(), in_import)
                        && let Some(function) = function
                    {
                        self.mark(name(function), true);
                    }
                }
                _ => {}
            }
        }
        marks_outer
    }
}

const TRACK_CALLER: &[&str] = &["track_caller"];

impl<'ast> Visit<'ast> for Declarations {
    fn visit_item_fn(&mut self, function: &'ast syn::ItemFn) {
        self.function(&function.attrs, &function.sig);
        visit::visit_item_fn(self, function);
    }

    fn visit_impl_item_fn(&mut self, method: &'ast syn::ImplItemFn) {
        self.function(&method.attrs, &method.sig);
        visit::visit_impl_item_fn(self, method);
    }

    fn visit_trait_item_fn(&mut self, method: &'ast syn::TraitItemFn) {
        self.function(&method.attrs, &method.sig);
        visit::visit_trait_item_fn(self, method);
    }

    fn visit_foreign_item_fn(&mut self, function: &'ast syn::ForeignItemFn) {
        self.function(&function.attrs, &function.sig);
        visit::visit_foreign_item_fn(self, function);
    }

    fn visit_use_rename(&mut self, import: &'ast syn::UseRename) {
        self.rename(&import.ident, &import.rename);
    }

    fn visit_token_stream(&mut self, tokens: &'ast TokenStream) {
        self.scan(tokens.clone(), false);
    }
}

/// Finds code that uses a function with the attribute. Expressions do, and so does a definition,
/// since a function pointer reports it. A name in doubt counts.
pub(super) struct Uses<'a> {
    names: &'a Marked,
    /// The parameters and local variables in scope, which hide a function of the same name.
    variables: Vec<String>,
    found: bool,
}

impl Uses<'_> {
    /// Visit code whose variables end with it.
    fn scope(&mut self, visit: impl FnOnce(&mut Self)) {
        let outside = self.variables.len();
        visit(self);
        self.variables.truncate(outside);
    }

    /// Visit an item, which sees no variable around it.
    fn apart(&mut self, visit: impl FnOnce(&mut Self)) {
        let outside = mem::take(&mut self.variables);
        visit(self);
        self.variables = outside;
    }

    /// Bring the variables of a pattern into scope. One with an attribute can be absent.
    fn bind(&mut self, visit: impl FnOnce(&mut Variables)) {
        let mut variables = Variables::default();
        visit(&mut variables);
        if !variables.conditional {
            self.variables.append(&mut variables.names);
        }
    }

    /// The tokens of a macro, or of code that the parser does not know.
    fn scan(&mut self, tokens: TokenStream) {
        let tokens: Vec<_> = tokens.into_iter().collect();
        for (index, token) in tokens.iter().enumerate() {
            let ident = match token {
                TokenTree::Ident(ident) => ident,
                TokenTree::Group(group) => {
                    self.scan(group.stream());
                    continue;
                }
                _ => continue,
            };
            let name = name(ident);
            if !self.names.functions.contains(&name) {
                continue;
            }
            let (mut before, after) = (tokens[..index].iter().rev(), &tokens[index + 1..]);
            let (last, previous) = (before.next(), before.next());
            let generic = is_punct(after.first(), ':')
                && is_punct(after.get(1), ':')
                && is_punct(after.get(2), '<');
            let is_call = generic
                || matches!(after.first(), Some(TokenTree::Group(group))
                    if group.delimiter() == Delimiter::Parenthesis);
            // Two dots are a range.
            self.found |= if is_punct(last, '.') && !is_punct(previous, '.') {
                is_call && self.names.methods.contains(&name)
            } else if is_punct(after.first(), ':') && !generic {
                // The name of a field, or a part of a path before its end.
                false
            } else {
                let in_path = is_punct(last, ':') && is_punct(previous, ':');
                in_path || !self.variables.contains(&name)
            };
        }
    }
}

impl<'ast> Visit<'ast> for Uses<'_> {
    /// Ripple treats an attribute that can run code apart.
    fn visit_attribute(&mut self, _: &'ast Attribute) {}

    fn visit_expr(&mut self, expression: &'ast Expr) {
        // The variables of `if let .. && ..` last until the end of the branch.
        if matches!(expression, Expr::Let(_) | Expr::Binary(_)) {
            visit::visit_expr(self, expression);
        } else {
            self.scope(|uses| visit::visit_expr(uses, expression));
        }
    }

    fn visit_expr_path(&mut self, expression: &'ast syn::ExprPath) {
        let path = &expression.path;
        self.found |= path.segments.last().is_some_and(|last| {
            let name = name(&last.ident);
            self.names.functions.contains(&name)
                && (path.get_ident().is_none() || !self.variables.contains(&name))
        });
        visit::visit_expr_path(self, expression);
    }

    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        self.found |= self.names.methods.contains(&name(&call.method));
        visit::visit_expr_method_call(self, call);
    }

    fn visit_signature(&mut self, signature: &'ast Signature) {
        self.found |= self.names.functions.contains(&name(&signature.ident));
        for argument in &signature.inputs {
            self.bind(|variables| variables.visit_fn_arg(argument));
        }
        visit::visit_signature(self, signature);
    }

    fn visit_token_stream(&mut self, tokens: &'ast TokenStream) {
        // Inside of an item, and after an import, the name can stand for the function again.
        if holds(tokens.clone(), &["fn", "const", "static", "use"]) {
            self.apart(|uses| uses.scan(tokens.clone()));
        } else {
            self.scan(tokens.clone());
        }
    }

    fn visit_item(&mut self, item: &'ast Item) {
        self.apart(|uses| visit::visit_item(uses, item));
    }

    fn visit_impl_item(&mut self, item: &'ast syn::ImplItem) {
        self.apart(|uses| visit::visit_impl_item(uses, item));
    }

    fn visit_trait_item(&mut self, item: &'ast syn::TraitItem) {
        self.apart(|uses| visit::visit_trait_item(uses, item));
    }

    fn visit_block(&mut self, block: &'ast syn::Block) {
        // An item of the block is nearer than a variable outside of it.
        if block.stmts.iter().any(|part| matches!(part, Stmt::Item(_))) {
            self.apart(|uses| visit::visit_block(uses, block));
        } else {
            self.scope(|uses| visit::visit_block(uses, block));
        }
    }

    fn visit_local(&mut self, local: &'ast syn::Local) {
        visit::visit_local(self, local);
        self.bind(|variables| variables.visit_local(local));
    }

    fn visit_expr_let(&mut self, condition: &'ast syn::ExprLet) {
        visit::visit_expr_let(self, condition);
        self.bind(|variables| variables.visit_pat(&condition.pat));
    }

    fn visit_expr_if(&mut self, branches: &'ast syn::ExprIf) {
        self.scope(|uses| {
            uses.visit_expr(&branches.cond);
            uses.visit_block(&branches.then_branch);
        });
        if let Some((_, other)) = &branches.else_branch {
            self.visit_expr(other);
        }
    }

    fn visit_arm(&mut self, arm: &'ast syn::Arm) {
        self.scope(|uses| {
            uses.bind(|variables| variables.visit_pat(&arm.pat));
            visit::visit_arm(uses, arm);
        });
    }

    fn visit_expr_for_loop(&mut self, each: &'ast syn::ExprForLoop) {
        self.visit_expr(&each.expr);
        self.bind(|variables| variables.visit_pat(&each.pat));
        self.visit_block(&each.body);
    }

    fn visit_expr_closure(&mut self, closure: &'ast syn::ExprClosure) {
        for input in &closure.inputs {
            self.bind(|variables| variables.visit_pat(input));
        }
        visit::visit_expr_closure(self, closure);
    }
}

/// The variables that a pattern declares.
#[derive(Default)]
struct Variables {
    names: Vec<String>,
    /// An attribute such as `cfg` can remove them.
    conditional: bool,
}

impl<'ast> Visit<'ast> for Variables {
    fn visit_attribute(&mut self, _: &'ast Attribute) {
        self.conditional = true;
    }

    fn visit_expr(&mut self, _: &'ast Expr) {}

    fn visit_pat_ident(&mut self, variable: &'ast syn::PatIdent) {
        self.names.push(name(&variable.ident));
        visit::visit_pat_ident(self, variable);
    }
}
