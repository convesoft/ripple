//! The last setup script of nextest decides the value.

#[test]
fn order() {
    assert_eq!(std::env::var("ORDER").unwrap(), "second");
}
