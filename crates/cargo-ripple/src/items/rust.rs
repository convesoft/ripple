//! Normalized functions and methods of one Rust file.

use std::collections::BTreeSet;
use std::mem;
use std::ops::Range;

use proc_macro2::{Delimiter, Group, Ident, Spacing, TokenStream, TokenTree};
use quote::{ToTokens, quote};
use sha2::{Digest, Sha256};
use syn::ext::IdentExt;
use syn::punctuated::Punctuated;
use syn::visit::{self, Visit};
use syn::visit_mut::{self, VisitMut};
use syn::{
    Attribute, Block, Expr, FnArg, ImplItem, Item, Macro, Meta, ReceiverKind, Signature, Token,
    TraitItem, Visibility,
};

use super::names::{Uses, WorkspaceNames};
use super::{ItemHash, ItemId, SourceItem, SourcePath};

/// One Rust file. A file that does not parse keeps its content digest, so an edit still shows.
#[derive(Clone, Debug)]
pub struct RustSource {
    pub path: SourcePath,
    /// A digest of the raw bytes.
    pub content: ItemHash,
    /// The parser's message when the functions are unknown.
    pub items: Result<RustItems, String>,
}

#[derive(Clone, Debug)]
pub struct RustItems {
    /// In source order. Several entries can share an [`ItemId`], for example under opposite `cfg`s.
    pub functions: Vec<Function>,
    /// A digest of everything outside `functions`: types, constants, imports, module
    /// declarations, macros, `impl` headers, and required trait methods.
    pub outside: ItemHash,
    pub outside_positions: Positions,
}

/// A function or method with a body. Functions nested in the body belong to it.
#[derive(Clone, Debug)]
pub struct Function {
    pub item: SourceItem,
    pub reach: BTreeSet<Reach>,
    pub positions: Positions,
    /// How many macro definitions, or modules that can export them, precede a function that
    /// invokes macros. Textual macro scope depends on source order, so moving the function past
    /// one can change its meaning.
    pub macro_scope: Option<usize>,
    /// A digest of the enclosing module attributes and `impl` or `trait` headers. It tells apart
    /// definitions that share an ID, such as methods of one type under opposite `cfg`s.
    pub(crate) context: ItemHash,
    /// A digest of what decides whether a call can resolve to this function: its context,
    /// visibility, receiver, and the conditions that make either available.
    pub(crate) resolution: ItemHash,
}

/// Why an edit to a function can affect code that never executes it.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Reach {
    /// A `const fn` or a procedural macro can run during compilation. So can a call that reports
    /// its position in the signature, or in a function with a local declaration.
    CompileTime,
    /// An attribute macro on the function or around it can generate other code.
    AttributeMacro,
    /// The body holds an `impl`, a macro, or an `extern` block, which can apply outside it.
    LocalDeclaration,
}

/// Digests of the source positions that the code can observe.
#[derive(Clone, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
pub struct Positions {
    /// Where the code invokes `line!()` or `column!()`, or names `Location`. For code that names a
    /// `#[track_caller]` function of the workspace, where every token of the code is.
    pub explicit: Option<Vec<u8>>,
    /// Where every token is, if a macro that Ripple does not know could read a position.
    pub opaque: Option<Vec<u8>>,
}

impl RustSource {
    /// Parse a file by itself. To compare positions, use [`Self::parse_in`].
    pub fn parse(path: SourcePath, bytes: &[u8]) -> Self {
        Self::parse_in(path, bytes, &WorkspaceNames::default())
    }

    /// Parse a file of a workspace that gives these names a meaning.
    // @mara implements ADR-ITEM-HASHES
    pub fn parse_in(path: SourcePath, bytes: &[u8], names: &WorkspaceNames) -> Self {
        let items = std::str::from_utf8(bytes)
            .map_err(|error| error.to_string())
            .and_then(|text| parse_items(&path, text, names).map_err(|error| error.to_string()));
        Self {
            path,
            content: digest(Sha256::new_with_prefix(bytes)),
            items,
        }
    }

    /// The functions whose span intersects a byte range. An empty result means that the range is
    /// empty or lies outside every known function, or that the file did not parse.
    pub fn functions_at(&self, range: Range<usize>) -> impl Iterator<Item = &Function> {
        self.items
            .iter()
            .flat_map(|items| &items.functions)
            .filter(move |function| {
                let span = function.item.byte_range();
                !range.is_empty() && span.start < range.end && range.start < span.end
            })
    }
}

fn parse_items(path: &SourcePath, text: &str, names: &WorkspaceNames) -> syn::Result<RustItems> {
    let mut file = syn::parse_file(text)?;
    // syn removes both prefixes before it assigns spans.
    let bom = if text.starts_with('\u{feff}') { 3 } else { 0 };
    let offset = bom + file.shebang.as_ref().map_or(0, String::len);
    TrailingCommas.visit_file_mut(&mut file);

    let mut extract = Extract {
        path,
        names,
        offset,
        functions: Vec::new(),
        macro_definitions: 0,
    };
    let root = Scope {
        name: String::new(),
        context: digest(Sha256::new()),
        in_macro: false,
    };
    extract.items(&mut file.items, &root);
    let outside = Fingerprint::of(file.to_token_stream(), false);
    let mut calls = OutsideCalls {
        names,
        positions: outside.positions,
    };
    calls.visit_file(&file);
    Ok(RustItems {
        functions: extract.functions,
        outside: outside.hash,
        outside_positions: calls.positions,
    })
}

/// Finds calls that can report their position outside every function, as in a constant. An import
/// or a declaration only gives the name, and its position means nothing.
struct OutsideCalls<'a> {
    names: &'a WorkspaceNames,
    positions: Positions,
}

impl<'ast> Visit<'ast> for OutsideCalls<'_> {
    /// Ripple treats an attribute that can run code apart.
    fn visit_attribute(&mut self, _: &'ast Attribute) {}

    /// Only an unknown macro stands here outside an expression. Its positions count already.
    fn visit_macro(&mut self, _: &'ast Macro) {}

    /// Code that the parser does not know.
    fn visit_token_stream(&mut self, tokens: &'ast TokenStream) {
        if self
            .names
            .reports_caller(|uses| uses.visit_token_stream(tokens))
        {
            self.positions.observe_all(tokens);
        }
    }

    fn visit_expr(&mut self, expression: &'ast Expr) {
        if self
            .names
            .reports_caller(|uses| uses.visit_expr(expression))
        {
            self.positions.observe_all(expression);
        }
    }
}

impl Positions {
    /// Count where every token of code is that uses a function that reports its caller.
    ///
    /// The name alone does not tell what the function reports. A path can begin on an earlier
    /// line, and `let f = here;` leaves the call to a later one. A function pointer reports the
    /// definition, which names the function too.
    // @mara implements REQ-UNCERTAIN-CHANGES
    fn observe_all(&mut self, code: &impl ToTokens) {
        let everywhere = Fingerprint::of(code.to_token_stream(), true)
            .positions
            .opaque;
        let hash = Sha256::new_with_prefix(self.explicit.take().unwrap_or_default())
            .chain_update(everywhere.unwrap_or_default());
        self.explicit = Some(hash.finalize().to_vec());
    }
}

/// The code around a function.
struct Scope {
    /// The prefix of a qualified name.
    name: String,
    context: ItemHash,
    /// An attribute macro receives this code.
    in_macro: bool,
}

impl Scope {
    /// Enter a module, `impl`, or `trait`. The header excludes the items inside.
    fn enter(&self, name: &str, attributes: &[Attribute], header: TokenStream) -> Self {
        Self {
            name: format!("{}{name}::", self.name),
            context: within(&self.context, header),
            in_macro: self.in_macro || attributes.iter().any(is_opaque),
        }
    }
}

fn within(context: &ItemHash, tokens: TokenStream) -> ItemHash {
    let tokens = Fingerprint::of(tokens, false).hash;
    digest(Sha256::new_with_prefix(context.as_bytes()).chain_update(tokens.as_bytes()))
}

/// Moves functions out of the syntax tree, leaving the code around them.
struct Extract<'a> {
    path: &'a SourcePath,
    names: &'a WorkspaceNames,
    offset: usize,
    functions: Vec<Function>,
    macro_definitions: usize,
}

impl Extract<'_> {
    fn items(&mut self, items: &mut Vec<Item>, scope: &Scope) {
        items.retain_mut(|item| {
            match item {
                Item::Fn(function) => {
                    let tokens = function.to_token_stream();
                    self.function(
                        scope,
                        &function.attrs,
                        &function.vis,
                        &function.sig,
                        &function.block,
                        tokens,
                    );
                    return false;
                }
                Item::Mod(module) => {
                    // A module in its own file can start with `#![macro_use]`.
                    if module.content.is_none()
                        || module.attrs.iter().any(|a| can_apply(&a.meta, "macro_use"))
                    {
                        self.macro_definitions += 1;
                    }
                    if let Some((_, items)) = &mut module.content {
                        let attributes = &module.attrs;
                        let header = quote!(#(#attributes)*);
                        let scope = scope.enter(&module.ident.to_string(), attributes, header);
                        self.items(items, &scope);
                    }
                }
                Item::Impl(implementation) => {
                    let items = mem::take(&mut implementation.items);
                    let target = implementation.self_ty.to_token_stream();
                    let name = match &implementation.trait_ {
                        Some((path, _)) => format!("<{} for {target}>", path.to_token_stream()),
                        None => format!("<{target}>"),
                    };
                    let header = implementation.to_token_stream();
                    let scope = scope.enter(&name, &implementation.attrs, header);
                    implementation.items = items;
                    implementation.items.retain(|item| {
                        let ImplItem::Fn(method) = item else {
                            return true;
                        };
                        let tokens = method.to_token_stream();
                        self.function(
                            &scope,
                            &method.attrs,
                            &method.vis,
                            &method.sig,
                            &method.block,
                            tokens,
                        );
                        false
                    });
                }
                Item::Trait(definition) => {
                    let items = mem::take(&mut definition.items);
                    let name = format!("<trait {}>", definition.ident);
                    let header = definition.to_token_stream();
                    let scope = scope.enter(&name, &definition.attrs, header);
                    definition.items = items;
                    definition.items.retain(|item| {
                        let TraitItem::Fn(method) = item else {
                            return true;
                        };
                        let Some(block) = &method.default else {
                            return true;
                        };
                        let tokens = method.to_token_stream();
                        let visibility = &Visibility::Inherited;
                        self.function(
                            &scope,
                            &method.attrs,
                            visibility,
                            &method.sig,
                            block,
                            tokens,
                        );
                        false
                    });
                }
                Item::Macro(_) => self.macro_definitions += 1,
                _ => {}
            }
            true
        });
    }

    fn function(
        &mut self,
        scope: &Scope,
        attributes: &[Attribute],
        visibility: &Visibility,
        signature: &Signature,
        block: &Block,
        tokens: TokenStream,
    ) {
        let in_macro = scope.in_macro || attributes.iter().any(is_opaque);
        let mut reach = BTreeSet::new();
        if signature.constness.is_some()
            || attributes.iter().any(|attribute| {
                ["proc_macro", "proc_macro_attribute", "proc_macro_derive"]
                    .iter()
                    .any(|name| attribute.path().is_ident(name))
            })
        {
            reach.insert(Reach::CompileTime);
        }
        if in_macro {
            reach.insert(Reach::AttributeMacro);
        }
        let mut local = LocalDeclarations(false);
        local.visit_block(block);
        if local.0 {
            reach.insert(Reach::LocalDeclaration);
        }

        let span = byte_span(&tokens, self.offset);
        let mut fingerprint = Fingerprint::of(tokens.clone(), in_macro);
        let reports_caller = self.names.reports_caller(|uses| {
            uses.visit_signature(signature);
            uses.visit_block(block);
        });
        if reports_caller {
            fingerprint.positions.observe_all(&tokens);
        }
        // Without a run of the function, other code can observe a length in the types of the
        // signature, or a local declaration. The name of the function is no such call.
        let in_types = |uses: &mut Uses| visit::visit_signature(uses, signature);
        if (reports_caller && local.0) || self.names.reports_caller(in_types) {
            reach.insert(Reach::CompileTime);
        }
        let id = ItemId {
            source: self.path.clone(),
            qualified_name: format!("{}{}", scope.name, signature.ident),
        };
        self.functions.push(Function {
            item: SourceItem::new(id, fingerprint.hash, span)
                .expect("a parsed function has at least the `fn` token"),
            reach,
            positions: fingerprint.positions,
            macro_scope: fingerprint.invokes_macros.then_some(self.macro_definitions),
            context: scope.context.clone(),
            resolution: within(
                &scope.context,
                resolution(attributes, visibility, signature),
            ),
        });
    }
}

/// The parts of a function that decide whether a path or method call can resolve to it. The
/// `mut` in `mut self` is only a binding.
fn resolution(
    attributes: &[Attribute],
    visibility: &Visibility,
    signature: &Signature,
) -> TokenStream {
    // A test function is absent from an ordinary build, even without an explicit cfg.
    let conditional = |attribute: &&Attribute| {
        let path = attribute.path();
        path.is_ident("cfg")
            || path.is_ident("cfg_attr")
            || path
                .segments
                .last()
                .is_some_and(|name| name.ident == "test")
    };
    let conditions = attributes.iter().filter(conditional);
    let receiver = match signature.inputs.first() {
        Some(FnArg::Receiver(receiver)) => {
            let conditions = receiver.attrs.iter().filter(conditional);
            let kind = match &receiver.kind {
                ReceiverKind::Reference(and, lifetime, mutability) => {
                    quote!(#and #lifetime #mutability self)
                }
                ReceiverKind::Typed(colon, kind) => quote!(self #colon #kind),
                _ => quote!(self),
            };
            quote!(#(#conditions)* #kind)
        }
        _ => TokenStream::new(),
    };
    // A private method has no visibility tokens. Keep its attributes separate from
    // the receiver's, since removing just the receiver leaves an associated function.
    quote!(#(#conditions)* #visibility (#receiver))
}

fn byte_span(tokens: &TokenStream, offset: usize) -> Range<usize> {
    let mut tokens = tokens.clone().into_iter();
    let first = tokens.next().map(|token| token.span().byte_range());
    let last = tokens.last().map(|token| token.span().byte_range());
    let start = first.as_ref().map_or(0, |range| range.start);
    let end = last.or(first).map_or(0, |range| range.end);
    start + offset..end + offset
}

/// Finds what a function body declares that other code can use without running the function.
struct LocalDeclarations(bool);

impl<'ast> Visit<'ast> for LocalDeclarations {
    fn visit_item(&mut self, item: &'ast Item) {
        self.0 |= matches!(item, Item::Impl(_) | Item::Macro(_) | Item::ForeignMod(_));
        visit::visit_item(self, item);
    }

    /// Other code can read a static by its symbol.
    fn visit_attribute(&mut self, attribute: &'ast Attribute) {
        self.visit_token_stream(&attribute.to_token_stream());
    }

    /// A macro can pass a declaration in its arguments on unchanged.
    fn visit_token_stream(&mut self, tokens: &'ast TokenStream) {
        const WORDS: [&str; 6] = [
            "impl",
            "extern",
            "macro_rules",
            "no_mangle",
            "export_name",
            "link_section",
        ];
        for token in tokens.clone() {
            match token {
                TokenTree::Ident(word) => self.0 |= WORDS.iter().any(|known| word.unraw() == known),
                TokenTree::Group(group) => self.visit_token_stream(&group.stream()),
                _ => {}
            }
        }
    }
}

/// Drops the commas that rustfmt adds when it wraps a list. `(a,)` keeps its comma because it is
/// a tuple. Macro arguments are not part of the syntax tree and stay verbatim.
struct TrailingCommas;

impl VisitMut for TrailingCommas {
    fn visit_expr_call_mut(&mut self, call: &mut syn::ExprCall) {
        call.args.pop_punct();
        visit_mut::visit_expr_call_mut(self, call);
    }

    fn visit_expr_method_call_mut(&mut self, call: &mut syn::ExprMethodCall) {
        call.args.pop_punct();
        visit_mut::visit_expr_method_call_mut(self, call);
    }

    fn visit_expr_array_mut(&mut self, array: &mut syn::ExprArray) {
        array.elems.pop_punct();
        visit_mut::visit_expr_array_mut(self, array);
    }

    fn visit_expr_tuple_mut(&mut self, tuple: &mut syn::ExprTuple) {
        if tuple.elems.len() > 1 {
            tuple.elems.pop_punct();
        }
        visit_mut::visit_expr_tuple_mut(self, tuple);
    }

    fn visit_expr_struct_mut(&mut self, literal: &mut syn::ExprStruct) {
        if literal.dot2_token.is_none() {
            literal.fields.pop_punct();
        }
        visit_mut::visit_expr_struct_mut(self, literal);
    }

    fn visit_signature_mut(&mut self, signature: &mut Signature) {
        if signature.variadic.is_none() {
            signature.inputs.pop_punct();
        }
        visit_mut::visit_signature_mut(self, signature);
    }

    fn visit_arm_mut(&mut self, arm: &mut syn::Arm) {
        // syn prints the comma between arms wherever the syntax requires one.
        arm.comma = None;
        visit_mut::visit_arm_mut(self, arm);
    }
}

struct Fingerprint {
    hash: ItemHash,
    positions: Positions,
    invokes_macros: bool,
}

impl Fingerprint {
    fn of(tokens: TokenStream, in_macro: bool) -> Self {
        let mut hasher = TokenHasher {
            content: Sha256::new(),
            all_positions: Sha256::new(),
            explicit: None,
            opaque: in_macro,
            invokes_macros: false,
        };
        hasher.stream(tokens, false);
        Self {
            hash: digest(hasher.content),
            positions: Positions {
                explicit: hasher.explicit.map(|hash| hash.finalize().to_vec()),
                opaque: hasher
                    .opaque
                    .then(|| hasher.all_positions.finalize().to_vec()),
            },
            invokes_macros: hasher.invokes_macros,
        }
    }
}

struct TokenHasher {
    content: Sha256,
    all_positions: Sha256,
    explicit: Option<Sha256>,
    opaque: bool,
    invokes_macros: bool,
}

impl TokenHasher {
    /// A `macro_rules!` body is a template. Its positions matter only where it is invoked.
    fn stream(&mut self, tokens: TokenStream, template: bool) {
        let tokens: Vec<_> = tokens.into_iter().collect();
        let mut template_body = None;
        for (index, token) in tokens.iter().enumerate() {
            position(&mut self.all_positions, token);
            match token {
                TokenTree::Ident(ident) => {
                    self.leaf(b'i', &ident.to_string());
                    // `std::panic::Location::caller()` reports where it is called. Another type
                    // of this name only selects more tests.
                    if !template && ident == "Location" {
                        position(self.explicit.get_or_insert_default(), token);
                    }
                    if !template {
                        match invocation(ident, &tokens[index + 1..]) {
                            Some(Invocation::Definition) => template_body = Some(index + 3),
                            Some(Invocation::Macro) => {
                                self.invocation(ident, &tokens[path_start(&tokens, index)]);
                            }
                            None => {}
                        }
                    }
                }
                TokenTree::Literal(literal) => self.leaf(b'l', &literal.to_string()),
                TokenTree::Punct(punct) => {
                    let kind = match punct.spacing() {
                        Spacing::Alone => b'p',
                        Spacing::Joint => b'j',
                    };
                    self.leaf(kind, punct.as_char().encode_utf8(&mut [0; 4]));
                }
                TokenTree::Group(group) => {
                    if !template && is_attribute(&tokens[..index], group) {
                        self.opaque |=
                            syn::parse2(group.stream()).map_or(true, |meta| opaque_meta(&meta));
                    }
                    let kind = match group.delimiter() {
                        Delimiter::Parenthesis => b'(',
                        Delimiter::Brace => b'{',
                        Delimiter::Bracket => b'[',
                        Delimiter::None => b'n',
                    };
                    self.content.update([kind]);
                    self.stream(group.stream(), template || template_body == Some(index));
                    self.content.update(b")");
                }
            }
        }
    }

    /// The length keeps adjacent tokens from running together.
    fn leaf(&mut self, kind: u8, text: &str) {
        self.content.update([kind]);
        self.content.update((text.len() as u64).to_le_bytes());
        self.content.update(text);
    }

    /// `line!()` and `column!()` report the start of the path that names them.
    fn invocation(&mut self, name: &Ident, path_start: &TokenTree) {
        self.invokes_macros = true;
        let name = name.to_string();
        if name == "line" || name == "column" {
            position(self.explicit.get_or_insert_default(), path_start);
        } else if !POSITION_FREE_MACROS.contains(&name.as_str()) {
            self.opaque = true;
        }
    }
}

fn position(hash: &mut Sha256, token: &TokenTree) {
    let start = token.span().start();
    hash.update((start.line as u64).to_le_bytes());
    hash.update((start.column as u64).to_le_bytes());
}

enum Invocation {
    Definition,
    Macro,
}

fn invocation(ident: &Ident, rest: &[TokenTree]) -> Option<Invocation> {
    let bang = matches!(rest.first(), Some(TokenTree::Punct(punct)) if punct.as_char() == '!');
    // In `if !(a)` or `return ![..]`, the word before `!` is a keyword.
    if !bang || is_keyword(ident) {
        return None;
    }
    match (rest.get(1), rest.get(2)) {
        (Some(TokenTree::Ident(_)), Some(TokenTree::Group(_))) if ident == "macro_rules" => {
            Some(Invocation::Definition)
        }
        (Some(TokenTree::Group(_)), _) => Some(Invocation::Macro),
        _ => None,
    }
}

/// Where the path that ends at `name` begins, so `std::line` begins at `std`.
fn path_start(tokens: &[TokenTree], name: usize) -> usize {
    let colon =
        |index: usize| matches!(&tokens[index], TokenTree::Punct(punct) if punct.as_char() == ':');
    let mut start = name;
    while start >= 2 && colon(start - 1) && colon(start - 2) {
        start -= 2;
        match start.checked_sub(1).map(|index| &tokens[index]) {
            // In `return ::std::line!()`, the path begins at the colons.
            Some(TokenTree::Ident(ident))
                if !is_keyword(ident)
                    || ["crate", "self", "super"].iter().any(|word| ident == word) =>
            {
                start -= 1;
            }
            _ => break,
        }
    }
    start
}

/// Whether `include!` could accept this text and a macro could run in it. Prose, data, and other
/// languages rarely split into Rust tokens.
pub(crate) fn can_invoke_macros(text: &str) -> bool {
    fn found(tokens: TokenStream) -> bool {
        let tokens: Vec<_> = tokens.into_iter().collect();
        tokens.iter().enumerate().any(|(index, token)| match token {
            TokenTree::Ident(ident) => invocation(ident, &tokens[index + 1..]).is_some(),
            TokenTree::Group(group) => {
                is_attribute(&tokens[..index], group) || found(group.stream())
            }
            _ => false,
        })
    }
    text.parse().is_ok_and(found)
}

/// Whether this text can bind the name of a standard macro to another one, here or in another file.
/// `None` if it does not split into Rust tokens.
///
/// An import under the original name does not count. It names the standard macro itself, one whose
/// definition counts, or one of another crate, which this cannot tell apart from a module.
pub(crate) fn can_replace_standard_macros(text: &str) -> Option<bool> {
    fn is_known(token: Option<&TokenTree>) -> bool {
        let Some(TokenTree::Ident(name)) = token else {
            return false;
        };
        let name = name.to_string();
        let name = name.strip_prefix("r#").unwrap_or(&name);
        name == "line" || name == "column" || POSITION_FREE_MACROS.contains(&name)
    }
    fn names(tokens: TokenStream, word: &str) -> bool {
        tokens.into_iter().any(|token| match token {
            TokenTree::Ident(ident) => ident == word,
            TokenTree::Group(group) => names(group.stream(), word),
            _ => false,
        })
    }
    fn found(tokens: TokenStream) -> bool {
        let tokens: Vec<_> = tokens.into_iter().collect();
        // An attribute `macro_use` precedes the current item.
        let mut macro_use = false;
        tokens.iter().enumerate().any(|(index, token)| {
            let rest = &tokens[index + 1..];
            match token {
                TokenTree::Ident(ident) if ident == "as" || ident == "macro" => {
                    is_known(rest.first())
                }
                TokenTree::Ident(ident) if ident == "macro_rules" => is_known(rest.get(1)),
                TokenTree::Ident(ident) if ident == "extern" && macro_use => {
                    let standard = ["std", "core", "alloc"];
                    matches!(rest, [TokenTree::Ident(word), TokenTree::Ident(name), ..]
                        if word == "crate" && !standard.iter().any(|known| name == known))
                }
                TokenTree::Group(group) if is_attribute(&tokens[..index], group) => {
                    macro_use |= names(group.stream(), "macro_use");
                    false
                }
                TokenTree::Group(group) => {
                    macro_use &= group.delimiter() != Delimiter::Brace;
                    found(group.stream())
                }
                TokenTree::Punct(punct) => {
                    macro_use &= punct.as_char() != ';';
                    false
                }
                _ => false,
            }
        })
    }
    text.parse().ok().map(found)
}

fn is_keyword(ident: &Ident) -> bool {
    syn::parse2::<syn::Ident>(ident.to_token_stream()).is_err()
}

pub(super) fn is_attribute(before: &[TokenTree], group: &Group) -> bool {
    let punct = |token: Option<&TokenTree>, expected| matches!(token, Some(TokenTree::Punct(punct)) if punct.as_char() == expected);
    let mut before = before.iter().rev();
    let last = before.next();
    group.delimiter() == Delimiter::Bracket
        && (punct(last, '#') || (punct(last, '!') && punct(before.next(), '#')))
}

/// Whether an attribute is `name`, or a `cfg_attr` that can expand to it.
pub(super) fn can_apply(meta: &Meta, name: &str) -> bool {
    let is = |name| matches!(meta.path().get_ident(), Some(ident) if ident.unraw() == name);
    is(name)
        || (is("cfg_attr")
            && arguments(meta).map_or(true, |arguments| {
                arguments.iter().skip(1).any(|meta| can_apply(meta, name))
            }))
}

fn arguments(meta: &Meta) -> syn::Result<Punctuated<Meta, Token![,]>> {
    meta.require_list()?
        .parse_args_with(Punctuated::parse_terminated)
}

fn is_opaque(attribute: &Attribute) -> bool {
    opaque_meta(&attribute.meta)
}

/// Whether an attribute can run a macro that Ripple does not know.
fn opaque_meta(meta: &Meta) -> bool {
    let path = meta.path();
    let (Some(first), Some(last)) = (path.segments.first(), path.segments.last()) else {
        return true;
    };
    if path.is_ident("derive") || path.is_ident("cfg_attr") {
        let Ok(arguments) = arguments(meta) else {
            return true;
        };
        return if path.is_ident("derive") {
            arguments.iter().any(|derive| {
                derive
                    .path()
                    .segments
                    .last()
                    .is_none_or(|name| !BUILT_IN_DERIVES.contains(&name.ident.to_string().as_str()))
            })
        } else {
            arguments.into_iter().skip(1).any(|meta| opaque_meta(&meta))
        };
    }
    let first = first.ident.to_string();
    let built_in = if path.segments.len() == 1 {
        BUILT_IN_ATTRIBUTES.contains(&first.as_str())
    } else {
        ["clippy", "diagnostic", "miri", "rustfmt"].contains(&first.as_str())
    };
    !(built_in || last.ident == "test")
}

fn digest(hash: Sha256) -> ItemHash {
    ItemHash(hash.finalize().to_vec().into())
}

/// Standard macros whose value ignores the call site. A panic message still names its line.
/// `thread_local` is absent. No hit names its initializer, which can call a function that reports
/// its caller.
const POSITION_FREE_MACROS: &[&str] = &[
    "assert",
    "assert_eq",
    "assert_ne",
    "cfg",
    "compile_error",
    "concat",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "env",
    "eprint",
    "eprintln",
    "file",
    "format",
    "format_args",
    "include",
    "include_bytes",
    "include_str",
    "matches",
    "module_path",
    "option_env",
    "panic",
    "print",
    "println",
    "stringify",
    "todo",
    "unimplemented",
    "unreachable",
    "vec",
    "write",
    "writeln",
];

const BUILT_IN_DERIVES: &[&str] = &[
    "Clone",
    "Copy",
    "Debug",
    "Default",
    "Eq",
    "Hash",
    "Ord",
    "PartialEq",
    "PartialOrd",
];

const BUILT_IN_ATTRIBUTES: &[&str] = &[
    "allow",
    "automatically_derived",
    "cfg",
    "cold",
    "crate_name",
    "crate_type",
    "default",
    "deny",
    "deprecated",
    "doc",
    "expect",
    "export_name",
    "feature",
    "forbid",
    "global_allocator",
    "ignore",
    "inline",
    "instruction_set",
    "link",
    "link_name",
    "link_ordinal",
    "link_section",
    "macro_export",
    "macro_use",
    "must_use",
    "naked",
    "no_implicit_prelude",
    "no_link",
    "no_main",
    "no_mangle",
    "no_std",
    "non_exhaustive",
    "panic_handler",
    "path",
    "proc_macro",
    "proc_macro_attribute",
    "proc_macro_derive",
    "recursion_limit",
    "repr",
    "should_panic",
    "target_feature",
    "track_caller",
    "type_length_limit",
    "unsafe",
    "used",
    "warn",
    "windows_subsystem",
];

#[cfg(test)]
mod tests {
    use super::can_replace_standard_macros;

    // @mara verifies ADR-BASELINE-VALUE
    #[test]
    fn a_new_meaning_of_a_standard_macro_name_is_found() {
        for text in [
            "use std::thread_local as format;",
            "fn f() { use a::{b, c as r#vec}; }",
            "macro_rules! assert { () => {} }",
            "macro print() {}",
            "#[macro_use] #[allow(unused)] extern crate other;",
            "#[cfg_attr(a, macro_use)] extern crate other;",
            "use a::b as line;",
        ] {
            assert_eq!(can_replace_standard_macros(text), Some(true), "{text}");
        }
        for text in [
            "use std::{env, fmt as f, panic}; use crate::format;",
            "macro_rules! own { ($a:expr, $t:ty) => { $a as $t } }",
            "#[macro_use] extern crate std; extern crate other;",
            "#[macro_use] mod macros; extern crate other;",
            "#[macro_use] mod macros { } extern crate other;",
            "fn f() -> u8 { format!(\"{}\", 1 as u8) }",
        ] {
            assert_eq!(can_replace_standard_macros(text), Some(false), "{text}");
        }
        assert_eq!(can_replace_standard_macros("an open ( bracket"), None);
    }
}
