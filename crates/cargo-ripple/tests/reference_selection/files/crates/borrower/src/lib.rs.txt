//! Compiles and reads Rust files of `lender` without depending on it.

#[path = "../../lender/src/code.rs"]
mod by_path;
mod by_include {
    include!("../../lender/src/code.rs");
}

#[test]
fn compiles_by_path() {
    assert_eq!(by_path::LIMIT, 1);
}

#[test]
fn compiles_by_include() {
    assert_eq!(by_include::LIMIT, 1);
}

#[test]
fn reads_text() {
    assert!(include_str!("../../lender/src/text.rs").contains("{ 1 }"));
}
