pub mod code;
pub mod text;

#[test]
fn own() {
    assert!(text::value() > 0);
}
