use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use cargo_ripple::PackageName;
use cargo_ripple::build::{ArtifactId, BuildArtifact};
use cargo_ripple::items::{ItemHash, ItemId, SourceItem, SourcePath};
use cargo_ripple::nextest::{TestBinaryId, TestId};

fn item_id(path: &str, name: &str) -> ItemId {
    ItemId {
        source: SourcePath::new(path).unwrap(),
        qualified_name: name.into(),
    }
}

// @mara verifies ADR-SHARED-IDENTITIES
#[test]
fn an_edit_matches_the_previous_item_even_after_a_line_shift() {
    let before = SourceItem::new(
        item_id("src/io.rs", "Reader::read"),
        ItemHash::new([1, 2]).unwrap(),
        10..42,
    )
    .unwrap();
    let after = SourceItem::new(
        item_id("./src/io.rs", "Reader::read"),
        ItemHash::new([3, 4]).unwrap(),
        25..60,
    )
    .unwrap();

    let previous = BTreeMap::from([(before.id.clone(), before)]);
    let matched = &previous[&after.id];
    assert_ne!(matched.hash, after.hash);
    assert_eq!(matched.byte_range(), 10..42);
    assert_eq!(after.byte_range(), 25..60);
    assert!(!previous.contains_key(&item_id("src/io.rs", "Writer::read")));
    assert!(!previous.contains_key(&item_id("tests/io.rs", "Reader::read")));
}

// @mara verifies ADR-SHARED-IDENTITIES
#[test]
fn source_paths_normalize_dot_components_and_reject_parent_traversal() {
    let source = SourcePath::new("./nested//src/./lib.rs").unwrap();
    assert_eq!(source.as_path(), Path::new("nested/src/lib.rs"));
    for path in [
        "",
        ".",
        "/checkout/src/lib.rs",
        "../lib.rs",
        "src/../lib.rs",
    ] {
        assert!(SourcePath::new(path).is_none(), "{path:?}");
    }
}

// @mara verifies ADR-SHARED-IDENTITIES
#[test]
fn missing_content_and_empty_spans_are_not_observations() {
    assert!(ItemHash::new([]).is_none());
    let id = item_id("src/lib.rs", "read");
    let hash = ItemHash::new([0]).unwrap();
    assert_eq!(hash.as_bytes(), &[0]);
    assert!(SourceItem::new(id, hash, 4..4).is_none());
}

fn binary(package: &str, nextest_id: &str) -> TestBinaryId {
    TestBinaryId {
        package: PackageName(package.into()),
        nextest_id: nextest_id.into(),
    }
}

// @mara verifies ADR-SHARED-IDENTITIES
#[test]
fn inventory_keys_preserve_package_binary_and_case_boundaries() {
    let case = |package, id, name: &str| TestId {
        binary: binary(package, id),
        name: name.into(),
    };
    let tests = BTreeSet::from([
        case("cli", "cli::bin/tool", "read"),
        case("cli", "cli::tool", "read"),
        case("cli", "cli::tool", "nested::read"),
        case("other", "cli::tool", "read"),
        case("cli", "cli::tool::nested", "read"),
    ]);

    assert_eq!(tests.len(), 5);
    assert!(tests.contains(&case("cli", "cli::tool", "nested::read")));
}

// @mara verifies ADR-SHARED-IDENTITIES
#[test]
fn a_rebuilt_test_and_its_child_resolve_to_distinct_artifacts() {
    let test = TestId {
        binary: binary("cli", "cli::tool"),
        name: "read".into(),
    };
    let harness = BuildArtifact {
        id: ArtifactId::Test(binary("cli", "cli::tool")),
        path: "worktree/target/debug/deps/tool-a1".into(),
    };
    let child = BuildArtifact {
        id: ArtifactId::Executable {
            package: PackageName("cli".into()),
            target: "tool".into(),
        },
        path: "worktree/target/debug/tool".into(),
    };
    let mut paths = BTreeMap::from([(harness.id, harness.path), (child.id, child.path)]);
    let key = ArtifactId::Test(test.binary);
    let original = paths.insert(key.clone(), "other/target/debug/deps/tool-b2".into());

    assert_eq!(
        original.unwrap(),
        Path::new("worktree/target/debug/deps/tool-a1")
    );
    assert_eq!(paths[&key], Path::new("other/target/debug/deps/tool-b2"));
    assert_eq!(paths.len(), 2);
}
