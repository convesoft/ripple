use std::collections::BTreeSet;

use cargo_ripple::items::changes::{PositionEvidence, SourceChanges, Uncertainty};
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
        ..Default::default()
    };
    assert_eq!(diff(SEARCH, &tested), expected);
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
    }
}
