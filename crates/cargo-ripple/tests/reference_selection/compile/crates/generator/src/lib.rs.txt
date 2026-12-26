//! Runs while `generated` and `expanded` compile.

pub fn key() -> u8 {
    1
}

#[test]
fn is_positive() {
    assert!(key() > 0);
}
