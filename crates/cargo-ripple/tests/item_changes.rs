use std::collections::BTreeSet;

use cargo_ripple::items::changes::{PositionEvidence, SourceChanges, Uncertainty};
use cargo_ripple::items::names::WorkspaceNames;
use cargo_ripple::items::rust::{Reach, RustSource};
use cargo_ripple::items::{ItemId, SourcePath};

fn source(text: &str) -> RustSource {
    RustSource::parse(SourcePath::new("src/lib.rs").unwrap(), text.as_bytes())
}

fn id(name: &str) -> ItemId {
    ItemId {
        source: SourcePath::new("src/lib.rs").unwrap(),
        qualified_name: name.into(),
    }
}

fn ids(names: &[&str]) -> BTreeSet<ItemId> {
    names.iter().map(|name| id(name)).collect()
}

fn diff(before: &str, after: &str) -> SourceChanges {
    let (before, after) = (source(before), source(after));
    for source in [&before, &after] {
        assert!(source.items.is_ok(), "{:?}", source.items);
    }
    SourceChanges::between(Some(&before), Some(&after))
}

fn changed(names: &[&str]) -> SourceChanges {
    SourceChanges {
        changed: ids(names),
        ..Default::default()
    }
}

fn uncertain(reasons: impl IntoIterator<Item = Uncertainty>) -> SourceChanges {
    SourceChanges {
        uncertain: reasons.into_iter().collect(),
        ..Default::default()
    }
}

const SEARCH: &str = "\
/// Finds a value.
#[inline]
fn search(values: &[u8], wanted: u8) -> bool {
    values.iter().any(|value| *value < wanted)
}

fn other() {}
";

// @mara verifies REQ-ITEM-CHANGES
#[test]
fn signature_attribute_and_body_edits_change_only_their_function() {
    for (from, to) in [
        ("wanted: u8", "wanted: impl Into<u8>"),
        ("#[inline]", "#[inline(never)]"),
        ("value < wanted", "value <= wanted"),
        ("Finds a value", "Finds one value"),
    ] {
        let edited = SEARCH.replace(from, to);
        assert_ne!(edited, SEARCH);
        assert_eq!(diff(SEARCH, &edited), changed(&["search"]), "{to}");
    }
}

// @mara verifies REQ-ITEM-CHANGES
#[test]
fn comments_formatting_and_moves_leave_functions_unchanged() {
    let before = "\
fn first(a: u8, b: u8) -> u8 { call(a, b) + match a { 0 => 1, _ => 2 } }
fn second() { println!(\"{}\", 1); }
";
    let after = "\
// A comment above.
fn second() {
    /* inside */
    println!(\"{}\", 1);
}

fn first(
    a: u8,
    b: u8,
) -> u8 {
    call(
        a, // why
        b,
    ) + match a {
        0 => 1,
        _ => 2,
    }
}
";
    assert!(diff(before, after).is_empty());
}

// @mara verifies REQ-ITEM-CHANGES
#[test]
fn normalization_keeps_tokens_that_carry_meaning() {
    for (before, after) in [
        ("fn f() { g((a,)) }", "fn f() { g((a)) }"),
        ("fn f() { a & &b }", "fn f() { a && b }"),
        ("fn f() { g(\"a b\") }", "fn f() { g(\"a  b\") }"),
        ("fn f() { vec![a, b] }", "fn f() { vec![a, b,] }"),
        ("fn f() { g(1, 23) }", "fn f() { g(12, 3) }"),
    ] {
        assert_eq!(diff(before, after), changed(&["f"]), "{after}");
    }
}

const READERS: &str = "\
mod io {
    impl Reader { fn read(&self) -> u8 { 1 } }
    impl Writer { fn read(&self) -> u8 { 1 } }
    impl Source for Reader { fn read(&self) -> u8 { 1 } }
    trait Source { fn read(&self) -> u8 { 1 } }
}
fn read() -> u8 { 1 }
";

// @mara verifies REQ-ITEM-CHANGES
#[test]
fn identical_bodies_keep_the_identity_of_their_owner() {
    let names = [
        ("impl Reader {", "io::<Reader>::read"),
        ("impl Writer {", "io::<Writer>::read"),
        ("impl Source for Reader {", "io::<Source for Reader>::read"),
        ("trait Source {", "io::<trait Source>::read"),
        ("}\nfn read()", "read"),
    ];
    for (owner, name) in names {
        let start = READERS.find(owner).unwrap();
        let body = start + READERS[start..].find("{ 1 }").unwrap();
        let mut after = READERS.to_owned();
        after.replace_range(body..body + 5, "{ 2 }");
        assert_eq!(diff(READERS, &after), changed(&[name]));
    }
}

// @mara verifies REQ-UNCERTAIN-CHANGES
#[test]
fn removed_added_and_renamed_functions_are_reported_by_name() {
    let after = SEARCH.replace("fn other()", "fn renamed()");
    let expected = SourceChanges {
        removed: ids(&["other"]),
        added: ids(&["renamed"]),
        uncertain: [Uncertainty::AddedFunction(id("renamed"))].into(),
        ..Default::default()
    };
    assert_eq!(diff(SEARCH, &after), expected);

    let tested = format!("{SEARCH}#[tokio::test]\nasync fn finds() {{}}\n");
    let expected = SourceChanges {
        added: ids(&["finds"]),
        uncertain: [Uncertainty::AddedFunction(id("finds"))].into(),
        ..Default::default()
    };
    assert_eq!(diff(SEARCH, &tested), expected);
}

// @mara verifies REQ-UNCERTAIN-CHANGES
#[test]
fn a_test_that_unchanged_code_can_newly_resolve_to_is_uncertain() {
    // `caller` runs the outer `prepare` until the module has its own.
    let module = |test| {
        format!(
            "fn prepare() {{}}\nmod tests {{ use super::*;\n{test}\n#[test] fn caller() {{ prepare() }} }}\n"
        )
    };
    let id = id("tests::prepare");
    let absent = module("");
    let present = module("#[test] fn prepare() {}");
    let expected = SourceChanges {
        added: [id.clone()].into(),
        uncertain: [Uncertainty::AddedFunction(id.clone())].into(),
        ..Default::default()
    };
    assert_eq!(diff(&absent, &present), expected);

    let hidden = module("#[cfg(windows)] #[test] fn prepare() {}");
    let expected = SourceChanges {
        changed: [id.clone()].into(),
        uncertain: [Uncertainty::Resolution(id.clone())].into(),
        ..Default::default()
    };
    assert_eq!(diff(&hidden, &present), expected);

    let edited = module("#[test] fn prepare() { 1; }");
    assert_eq!(diff(&present, &edited), changed(&["tests::prepare"]));
}

// @mara verifies REQ-UNCERTAIN-CHANGES
#[test]
fn removing_the_test_attribute_can_shadow_an_import_in_an_ordinary_build() {
    let before = "fn prepare() {}\nmod inner { use super::*; #[test] fn prepare() {} fn call() { prepare() } }";
    let after = before.replace("#[test] ", "");
    let expected = SourceChanges {
        changed: ids(&["inner::prepare"]),
        uncertain: [Uncertainty::Resolution(id("inner::prepare"))].into(),
        ..Default::default()
    };
    assert_eq!(diff(before, &after), expected);
}

// @mara verifies REQ-UNCERTAIN-CHANGES
#[test]
fn an_edit_behind_a_shared_identity_is_ambiguous() {
    let before = "#[cfg(unix)]\nfn f() { 1 }\n#[cfg(windows)]\nfn f() { 2 }\n";
    let swapped = "#[cfg(windows)]\nfn f() { 2 }\n#[cfg(unix)]\nfn f() { 1 }\n";
    assert!(diff(before, swapped).is_empty());
    let expected = SourceChanges {
        ambiguous: ids(&["f"]),
        ..Default::default()
    };
    assert_eq!(diff(before, &before.replace('2', "3")), expected);
    let single = "#[cfg(unix)]\nfn f() { 1 }\n";
    assert_eq!(diff(before, single), expected);
    assert_eq!(source(before).functions_at(0..before.len()).count(), 2);
}

// @mara verifies REQ-UNCERTAIN-CHANGES
#[test]
fn definitions_that_trade_conditional_owners_are_not_unchanged() {
    let owners = [
        "#[cfg(unix)] impl S { fn f() { 1 } }\n#[cfg(windows)] impl S { fn f() { 2 } }\n",
        "#[cfg(unix)] mod m { impl S { fn f() { 1 } } }\n#[cfg(windows)] mod m { impl S { fn f() { 2 } } }\n",
        "mod m { #![cfg(unix)] mod n { fn f() { 1 } } }\nmod m { #![cfg(windows)] mod n { fn f() { 2 } } }\n",
        "#[cfg(unix)] trait T { fn f() { 1 } }\n#[cfg(windows)] trait T { fn f() { 2 } }\n",
        "impl T for S<u8> where A: B { fn f() { 1 } }\nimpl T for S<u8> where A: C { fn f() { 2 } }\n",
    ];
    for (before, name) in owners.into_iter().zip([
        "<S>::f",
        "m::<S>::f",
        "m::n::f",
        "<trait T>::f",
        "<T for S < u8 >>::f",
    ]) {
        let swapped = before.replace('1', "3").replace('2', "1").replace('3', "2");
        let expected = SourceChanges {
            ambiguous: ids(&[name]),
            ..Default::default()
        };
        assert_eq!(diff(before, &swapped), expected, "{before}");
        assert!(diff(before, &format!("// A comment.\n{before}")).is_empty());
    }

    // A lone definition can move between owners that both stay in the file.
    let before = "#[cfg(unix)] impl S { fn f() {} }\n#[cfg(windows)] impl S { }\n";
    let after = "#[cfg(unix)] impl S { }\n#[cfg(windows)] impl S { fn f() {} }\n";
    assert_eq!(diff(before, after).changed, ids(&["<S>::f"]));
}

// @mara verifies REQ-UNCERTAIN-CHANGES
#[test]
fn a_function_that_unchanged_code_can_newly_resolve_to_is_uncertain() {
    // `S.f()` calls `T::f` until the inherent method also takes `&self` and is visible.
    let method = "impl T for S { fn f(&self) {} }\nimpl S { pub fn f(&self, n: u8) { 1 } }\n";
    for hidden in [
        "pub fn f(&mut self, n: u8)",
        "pub fn f(self: &mut Self, n: u8)",
        "pub fn f(n: u8)",
        "fn f(&self, n: u8)",
        "#[cfg(windows)] pub fn f(&self, n: u8)",
    ] {
        let before = method.replace("pub fn f(&self, n: u8)", hidden);
        let expected = SourceChanges {
            changed: ids(&["<S>::f"]),
            uncertain: [Uncertainty::Resolution(id("<S>::f"))].into(),
            ..Default::default()
        };
        assert_eq!(diff(&before, method), expected, "{hidden}");
    }
    for same in ["n: u16", "mut n: u8"] {
        let after = method.replace("n: u8", same);
        assert_eq!(diff(method, &after), changed(&["<S>::f"]), "{same}");
    }

    // rustc removes a receiver whose condition is false, which leaves an associated function.
    for (before, after) in [
        ("#[cfg(windows)]", "#[cfg(unix)]"),
        ("#[cfg_attr(unix, cfg(windows))]", ""),
    ] {
        let receiver = |condition| method.replace("(&self, n", &format!("({condition} &self, n"));
        let expected = SourceChanges {
            changed: ids(&["<S>::f"]),
            uncertain: [Uncertainty::Resolution(id("<S>::f"))].into(),
            ..Default::default()
        };
        assert_eq!(
            diff(&receiver(before), &receiver(after)),
            expected,
            "{before}"
        );
    }

    // Swapped receivers change the method that each platform resolves.
    let before =
        "#[cfg(unix)] impl S { fn f(&self) {} }\n#[cfg(windows)] impl S { fn f(&mut self) {} }\n";
    let after =
        "#[cfg(unix)] impl S { fn f(&mut self) {} }\n#[cfg(windows)] impl S { fn f(&self) {} }\n";
    let expected = SourceChanges {
        ambiguous: ids(&["<S>::f"]),
        uncertain: [Uncertainty::Resolution(id("<S>::f"))].into(),
        ..Default::default()
    };
    assert_eq!(diff(before, after), expected);
}

// @mara verifies REQ-UNCERTAIN-CHANGES
#[test]
fn disabling_a_method_differs_from_disabling_only_its_receiver() {
    // On Linux, S::f() changes from the trait function to the inherent function.
    let before = "struct S; trait T { fn f() -> u8 { 1 } } impl T for S {}
        impl S { #[cfg(windows)] fn f(&self) -> u8 { 2 } }
        fn call() -> u8 { S::f() }";
    let after = before.replace("#[cfg(windows)] fn f(&self)", "fn f(#[cfg(windows)] &self)");
    let expected = SourceChanges {
        changed: ids(&["<S>::f"]),
        uncertain: [Uncertainty::Resolution(id("<S>::f"))].into(),
        ..Default::default()
    };
    assert_eq!(diff(before, &after), expected);
}

// @mara verifies REQ-UNCERTAIN-CHANGES
#[test]
fn code_outside_functions_and_unparsed_files_are_uncertain() {
    let before = "mod a;\nmacro_rules! m { () => { 1 } }\nconst N: u8 = 1;\ntrait T { fn r(); }\nimpl T for u8 { fn r() {} }\nfn f() { m!() }\n";
    for (from, to) in [
        ("mod a;", "mod b;"),
        ("=> { 1 }", "=> { 2 }"),
        ("N: u8 = 1", "N: u8 = 2"),
        ("fn r();", "fn r(self);"),
        ("impl T for u8", "#[cfg(unix)] impl T for u8"),
    ] {
        let changes = diff(before, &before.replace(from, to));
        assert_eq!(changes, uncertain([Uncertainty::OutsideFunctions]), "{to}");
    }

    let broken = source("fn f( {");
    assert!(broken.items.is_err());
    let binary = RustSource::parse(SourcePath::new("src/lib.rs").unwrap(), &[0xff]);
    for pair in [(&source("fn f() {}"), &broken), (&broken, &binary)] {
        let changes = SourceChanges::between(Some(pair.0), Some(pair.1));
        assert_eq!(changes, uncertain([Uncertainty::Unparsed]));
    }
    assert!(SourceChanges::between(Some(&broken), Some(&broken)).is_empty());
}

// @mara verifies REQ-UNCERTAIN-CHANGES
#[test]
fn a_line_shift_is_uncertain_only_where_code_can_observe_it() {
    let position = |item: Option<&str>, evidence| {
        uncertain([Uncertainty::Position {
            item: item.map(id),
            evidence,
        }])
    };
    use PositionEvidence::{Explicit, UnknownMacro};
    for (text, expected) in [
        ("fn f() { assert!(!(a), \"{}\", 1); }", uncertain([])),
        ("#[derive(Debug, Clone)]\nstruct S;", uncertain([])),
        ("#[test]\nfn f() {}", uncertain([])),
        ("fn f() -> u32 { line!() }", position(Some("f"), Explicit)),
        (
            "fn f() { println!(\"{}\", std::column!()); }",
            position(Some("f"), Explicit),
        ),
        ("const L: u32 = line!();", position(None, Explicit)),
        (
            "fn f() { std::panic::Location::caller(); }",
            position(Some("f"), Explicit),
        ),
        ("fn f() { custom!(a) }", position(Some("f"), UnknownMacro)),
        ("#[derive(Custom)]\nstruct S;", position(None, UnknownMacro)),
        (
            "#[cfg_attr(unix, derive(Custom))]\nstruct S;",
            position(None, UnknownMacro),
        ),
        ("#[custom]\nfn f() {}", position(Some("f"), UnknownMacro)),
    ] {
        assert_eq!(
            diff(text, &format!("// A comment.\n{text}")),
            expected,
            "{text}"
        );
        assert!(
            diff(text, &format!("{text}\n// A comment.\n")).is_empty(),
            "{text}"
        );
    }
}

/// Compare two versions of `src/lib.rs` in a workspace whose other file does not change.
fn diff_beside(other: &str, before: &str, after: &str) -> SourceChanges {
    let parse = |text: &str| {
        let names = WorkspaceNames::of([other, text].map(str::as_bytes).iter().copied());
        let path = SourcePath::new("src/lib.rs").unwrap();
        let source = RustSource::parse_in(path, text.as_bytes(), &names);
        assert!(source.items.is_ok(), "{:?}", source.items);
        source
    };
    SourceChanges::between(Some(&parse(before)), Some(&parse(after)))
}

fn moved(item: Option<&str>) -> SourceChanges {
    uncertain([Uncertainty::Position {
        item: item.map(id),
        evidence: PositionEvidence::Explicit,
    }])
}

// @mara verifies REQ-UNCERTAIN-CHANGES
#[test]
fn a_line_shift_shows_in_code_that_names_a_function_that_reports_its_caller() {
    let here = "#[track_caller] pub fn here() -> u32 { 1 }\n\
                trait T { #[track_caller] fn by<F: Fn(u8)>(&self, f: F); }";
    for (code, expected) in [
        ("const X: u32 = here();", moved(None)),
        ("const X: bool = matches!(here(), 3);", moved(None)),
        ("impl S { const X: u32 = other::here(); }", moved(None)),
        ("static X: [u8; other::here()] = [];", moved(None)),
        ("fn f() { let line = here(); }", moved(Some("f"))),
        ("fn f() { vec![here()]; }", moved(Some("f"))),
        ("fn f() { format!(\"{}\", here()); }", moved(Some("f"))),
        ("fn f() { write!(w, \"{}\", here()); }", moved(Some("f"))),
        ("fn f() { assert_eq!(here(), 3); }", moved(Some("f"))),
        ("fn f() { r#here(); }", moved(Some("f"))),
        ("fn f() { here::<u8>(); }", moved(Some("f"))),
        ("fn f() { 0..here(); }", moved(Some("f"))),
        ("fn f() { value.by(1); }", moved(Some("f"))),
        ("fn f() { value.by::<u8>(1); }", moved(Some("f"))),
        ("fn f() { T::by(&value, 1); }", moved(Some("f"))),
        ("fn f() { let g = here; g(); }", moved(Some("f"))),
        ("fn f() { apply(here); }", moved(Some("f"))),
        // An import and a declaration call nothing.
        ("use other::here; fn f() {}", uncertain([])),
        ("mod here {} trait T { fn here(); }", uncertain([])),
        ("fn f() { there(); }", uncertain([])),
        // `here` takes no `self`, so this method is another one.
        ("fn f() { value.here(); }", uncertain([])),
        // A field, a module, and a variable that nothing reads.
        ("fn f() { S { here: 1 }.here; }", uncertain([])),
        ("fn f() { here::other(); }", uncertain([])),
        ("fn f(here: u8) {}", uncertain([])),
        ("fn f() { let here = here(); }", moved(Some("f"))),
    ] {
        let shifted = format!("\n{code}");
        assert_eq!(diff_beside(here, code, &shifted), expected, "{code}");
        assert!(diff_beside("", code, &shifted).is_empty(), "{code}");
    }

    // The call moves, although the name does not.
    for (before, after) in [
        ("{ <S as T>::here() }", "{<S as T> ::here() }"),
        ("{ let g = here; g(); }", "{ let g = here;\ng(); }"),
    ] {
        let function = |body| format!("fn f() {body}");
        let changes = diff_beside(here, &function(before), &function(after));
        assert_eq!(changes, moved(Some("f")), "{after}");
    }
}

// @mara verifies REQ-UNCERTAIN-CHANGES
#[test]
fn every_way_to_mark_a_function_that_reports_its_caller_counts() {
    let call = "fn f() { here(); }";
    let shifted = format!("\n{call}");
    for definition in [
        "#[track_caller] #[inline] pub(crate) const unsafe extern \"C\" fn here() {}",
        "#[cfg_attr(unix, inline, cfg_attr(unix, track_caller))] fn here() {}",
        "#[r#track_caller] fn here() {}",
        "fn here() { #![allow(unused)] #![track_caller] }",
        "fn outer() { #[track_caller] fn here() {} }",
        "trait T { #[track_caller] fn here(&self); }",
        "impl T for S { #[track_caller] fn here(&self) {} }",
        "macro_rules! define { () => { #[track_caller] fn here() {} } }",
        "#!/usr/bin/env don't\n#[track_caller] fn here() {}",
        "#!/usr/bin/env run /*\n#[track_caller] fn there() {} use there as here; // */",
        "#!/* reason */[allow(unused)] use there as here;\n#[track_caller] fn there() {}",
        "\u{feff}#![allow(unused)] #[track_caller] fn r#here() {}",
        "#[track_caller] fn there() {} pub use there as here;",
        // The second import uses the name from the first.
        "use a::{b::{second as here}}; use a::{first as second}; #[track_caller] fn first() {}",
    ] {
        let changes = diff_beside(definition, call, &shifted);
        assert_eq!(changes, moved(Some("f")), "{definition}");
    }
    for definition in [
        "fn here() {}",
        "#[track_caller] fn there() {} fn here() {}",
        "#[doc = \"track_caller\"] fn here() {}",
        "#[cfg(any(test, track_caller))] fn here() {}",
        "#[cfg_attr(track_caller, inline)] fn here() {}",
        "#[track_caller] fn there() {} fn g() { there as here; }",
        "#[track_caller] fn there() {} use there as _;",
        "#[track_caller] fn there(",
    ] {
        let changes = diff_beside(definition, call, &shifted);
        assert!(changes.is_empty(), "{definition}");
    }
}

// @mara verifies REQ-UNCERTAIN-CHANGES
#[test]
fn no_variable_hides_a_function_that_reports_its_caller() {
    let here = "#[track_caller] pub const fn here() -> u32 { 1 }";
    let mut missed = Vec::new();
    for body in [
        "let f = here; let here = f();",
        "let here = 1; let f = other::here; f();",
        "let here = 1; vec![{ let f = other::here; f() }];",
        "{ let here = 1; } let f = here;",
        "if let Some(here) = g() {} else { apply(here); }",
        "match g() { Some(here) => 1, _ => apply(here) };",
        "(|here: u8| here)(1); apply(here);",
        "for here in here {}",
        "let here = 1; fn inner() { apply(here); }",
        "let here = 1; const F: fn() -> u32 = here;",
        "let here = 1; { use other::here; apply(here); }",
        "let here = 1; vec![{ use other::here; apply(here) }];",
        "trait T { fn a(here: u8) {} const F: fn() -> u32 = here; }",
        "#[cfg(any())] let here = 1; apply(here);",
        "|#[cfg(any())] here: u8| apply(here);",
        // A pattern can hold an expression, which sees none of its variables.
        "match g() { Row::<{ here() as usize }>(here) => 1 };",
        "|Row::<{ here() as usize }>(here)| 1;",
        "for Row::<{ here() as usize }>(row) in g() {}",
        "let Row::<{ here() as usize }>(here) = g();",
        "if let Row::<{ here() as usize }>(here) = g() {}",
        "let row: [u8; here() as usize] = g();",
    ] {
        let code = format!("fn f() {{ {body} }}");
        let changes = diff_beside(here, &code, &format!("\n{code}"));
        let position = moved(Some("f")).uncertain;
        if !changes.uncertain.is_superset(&position) {
            missed.push(body);
        }
    }
    assert_eq!(missed, [""; 0]);

    for body in [
        // The import calls nothing.
        "use other::here; g(2);",
        "use other::{here as there}; g(2);",
        "#[cfg(here)] g(2);",
    ] {
        let code = format!("fn f() {{ {body} }}");
        let changes = diff_beside(here, &code, &format!("\n{code}"));
        assert!(changes.is_empty(), "{body}");
    }
}

// @mara verifies REQ-UNCERTAIN-CHANGES
#[test]
fn a_call_that_code_can_observe_without_running_the_function_reaches_the_package() {
    let here = "#[track_caller] pub const fn here() -> u32 { 1 }";
    let mut expected = moved(Some("f"));
    let reach = Uncertainty::Reach(id("f"), Reach::CompileTime);
    expected.uncertain.insert(reach);
    let mut missed = Vec::new();
    for code in [
        "fn f() -> [u8; here() as usize] { g() }",
        "fn f(_: [u8; here() as usize]) {}",
        "fn f<T>() where T: Bound<{ here() as usize }> {}",
        "fn f() { impl S { const LINE: u32 = here(); } }",
        "fn f() { same! { impl S { const LINE: u32 = here(); } } }",
        "fn f() { #[unsafe(no_mangle)] static LINE: u32 = here(); }",
    ] {
        let mut changes = diff_beside(here, code, &format!("\n{code}"));
        // `same!` can observe its own position too.
        changes.uncertain.remove(&Uncertainty::Position {
            item: Some(id("f")),
            evidence: PositionEvidence::UnknownMacro,
        });
        if changes != expected {
            missed.push(code);
        }
    }
    assert_eq!(missed, [""; 0]);
}

// @mara verifies REQ-UNCERTAIN-CHANGES
#[test]
fn the_spelling_of_a_declaration_does_not_hide_a_function_that_reports_its_caller() {
    let mut missed = Vec::new();
    for (definition, call) in [
        (
            "#[track_caller] fn a() {} use a as/* public */here;",
            "here()",
        ),
        ("#[track_caller] fn a() {} use{a/**/as here};", "here()"),
        (
            "impl S { #[track_caller] fn here<T: Bound<{ 1 + 1 }>>(&self, _: T) {} }",
            "x.here(1)",
        ),
        (
            "impl S { #[track_caller] fn here(self: Box<Self>) {} }",
            "x.here()",
        ),
        ("fn here() -> fn() { #![track_caller] g }", "here()"),
        (
            "fn here(_: [u8; { fn a() {} 1 }]) { #![track_caller] }",
            "here(x)",
        ),
        ("extern \"Rust\" { #[track_caller] fn here(); }", "here()"),
        // One character, and a letter with a combining accent.
        ("#[track_caller] fn caf\u{e9}() {}", "cafe\u{301}()"),
        ("#[track_caller] fn cafe\u{301}() {}", "vec![caf\u{e9}()]"),
        // In a macro, only the tokens tell.
        ("m! { fn here() -> fn() { #![track_caller] g } }", "here()"),
        (
            "m! { #[track_caller] fn here<T: B<{ 1 }>>(&self) {} }",
            "x.here()",
        ),
        (
            "#[track_caller] fn a() {} m! { use a as/**/here; }",
            "here()",
        ),
        // The parser does not know this item.
        ("unknown item; #[track_caller] fn here() {}", "here()"),
        (
            "#!/usr/bin/env don't\nunknown item; #[track_caller] fn here() {}",
            "here()",
        ),
    ] {
        let call = format!("fn f() {{ {call}; }}");
        let changes = diff_beside(definition, &call, &format!("\n{call}"));
        if changes != moved(Some("f")) {
            missed.push(definition);
        }
    }
    assert_eq!(missed, [""; 0]);
    // The argument is no receiver.
    let definition = "#[track_caller] fn here(_: self::S) {}";
    let call = "fn f() { x.here(); }";
    assert!(diff_beside(definition, call, &format!("\n{call}")).is_empty());
}

// @mara verifies REQ-UNCERTAIN-CHANGES
#[test]
fn a_qualified_position_macro_is_observed_at_the_start_of_its_path() {
    let shifted = uncertain([Uncertainty::Position {
        item: Some(id("f")),
        evidence: PositionEvidence::Explicit,
    }]);
    for (before, after) in [
        ("{ std::column!() }", "{std:: column!() }"),
        ("{ ::std::column!() }", "{:: std::column!() }"),
        ("{ return ::std::column!() }", "{ return::std ::column!() }"),
        ("{ g(core::line!()) }", "{ g(\ncore::line!()) }"),
    ] {
        let function = |body| format!("fn f() -> u32 {body}");
        assert_eq!(
            diff(&function(before), &function(after)),
            shifted,
            "{after}"
        );
    }
    let inside = "fn f() -> u32 { std::column!() }";
    let spaced = "fn f() -> u32 { std:: column !() }";
    assert!(diff(inside, spaced).is_empty());
}

// @mara verifies REQ-UNCERTAIN-CHANGES
#[test]
fn edits_that_reach_past_runtime_coverage_say_why() {
    for (before, reach) in [
        ("const fn f() -> u8 { 1 }", Reach::CompileTime),
        (
            "#[proc_macro] pub fn f(t: T) -> T { 1 }",
            Reach::CompileTime,
        ),
        ("#[custom] fn f() -> u8 { 1 }", Reach::AttributeMacro),
        (
            "fn f() { impl T for u8 { const N: u8 = 1; } }",
            Reach::LocalDeclaration,
        ),
        // The macro can pass its arguments on unchanged.
        (
            "fn f() { same! { impl T for u8 { const N: u8 = 1; } } }",
            Reach::LocalDeclaration,
        ),
        (
            "fn f() { let x = g(same! { { extern \"C\" { fn h(_: [u8; 1]); } } }); }",
            Reach::LocalDeclaration,
        ),
        // Other code can read the static by its symbol.
        (
            "fn f() { #[unsafe(no_mangle)] static N: u8 = 1; }",
            Reach::LocalDeclaration,
        ),
        (
            "fn f() { #[unsafe(r#no_mangle)] static N: u8 = 1; }",
            Reach::LocalDeclaration,
        ),
    ] {
        let expected = SourceChanges {
            changed: ids(&["f"]),
            uncertain: [Uncertainty::Reach(id("f"), reach)].into(),
            ..Default::default()
        };
        assert_eq!(
            diff(before, &before.replace('1', "2")),
            expected,
            "{before}"
        );
    }
    let inside = "#[custom] impl S { fn f() { 1 } }";
    let changes = diff(inside, &inside.replace('1', "2"));
    let reason = Uncertainty::Reach(id("<S>::f"), Reach::AttributeMacro);
    assert_eq!(changes.uncertain, [reason].into());
}

// @mara verifies REQ-UNCERTAIN-CHANGES
#[test]
fn moving_a_macro_user_past_a_definition_is_uncertain() {
    let one = "macro_rules! vec { () => { 1 } }\n";
    let two = "macro_rules! vec { () => { 2 } }\n";
    let user = "fn f() -> u8 { vec!() }\n";
    let changes = diff(&format!("{one}{user}{two}"), &format!("{one}{two}{user}"));
    assert_eq!(changes, uncertain([Uncertainty::MacroScope(id("f"))]));
    let plain = "fn f() -> u8 { 1 }\n";
    assert!(diff(&format!("{one}{plain}{two}"), &format!("{one}{two}{plain}")).is_empty());
}

// @mara verifies REQ-UNCERTAIN-CHANGES
#[test]
fn moving_a_macro_user_past_a_module_that_can_export_macros_is_uncertain() {
    let define = "macro_rules! value { () => { 1 } }";
    let user = "fn call() -> u8 { value!() }";
    let plain = "fn call() -> u8 { 1 }";
    // The blank line keeps the function on its line, so only the order differs.
    let around = |module, function| {
        (
            format!("{define}\n\n{function}\n{module}\n"),
            format!("{define}\n{module}\n{function}\n\n"),
        )
    };
    for module in [
        "#[macro_use] mod macros;",
        "#[cfg_attr(unix, macro_use)] mod macros;",
        "#[cfg_attr(unix, allow(unused), cfg_attr(unix, macro_use))] mod macros;",
        "#[cfg_attr(unix, macro_use)] mod macros {}",
        // The file can start with `#![macro_use]`.
        "mod macros;",
    ] {
        let (before, after) = around(module, user);
        let expected = uncertain([Uncertainty::MacroScope(id("call"))]);
        assert_eq!(diff(&before, &after), expected, "{module}");
        let (before, after) = around(module, plain);
        assert!(diff(&before, &after).is_empty(), "{module}");
    }
    // This module's macros end with it.
    let (before, after) = around("#[cfg_attr(unix, allow(unused))] mod macros {}", user);
    assert!(diff(&before, &after).is_empty());
}

// @mara verifies ADR-ITEM-HASHES
#[test]
fn byte_spans_cover_the_exact_source_of_each_function() {
    for prefix in [
        "",
        "\u{feff}",
        "#!/usr/bin/env rust\n",
        "\u{feff}#!/bin/é\r\n// ü\r\n",
    ] {
        let text = format!(
            "{prefix}const É: &str = \"é\";\r\n/// Ünit.\r\n#[inline]\r\npub fn a() {{\r\n    \"ß\";\r\n}}\r\nimpl S {{ fn b() {{ fn inner() {{}} }} }}\r\n"
        );
        let source = source(&text);
        let spans: Vec<_> = source
            .functions_at(0..text.len())
            .map(|function| &text[function.item.byte_range()])
            .collect();
        assert_eq!(
            spans,
            [
                "/// Ünit.\r\n#[inline]\r\npub fn a() {\r\n    \"ß\";\r\n}",
                "fn b() { fn inner() {} }"
            ],
            "{prefix:?}"
        );
        let inner = text.find("inner").unwrap();
        let hits: Vec<_> = source.functions_at(inner..inner + 5).collect();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].item.id, id("<S>::b"));
        assert_eq!(source.functions_at(0..prefix.len()).count(), 0);
        assert_eq!(source.functions_at(inner..inner).count(), 0);
    }
}
