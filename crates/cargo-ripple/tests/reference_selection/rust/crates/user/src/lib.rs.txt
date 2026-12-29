//! Uses code of `base` that leaves no hit.

#[test]
fn limit() {
    assert_eq!(base::limits::LIMIT, 4);
}

#[test]
fn total() {
    assert_eq!(base::limits::TOTAL, 8);
}

#[test]
fn step() {
    assert_eq!(base::step!(), 1);
}

#[test]
fn increments() {
    assert_eq!(base::arithmetic::increment(2), 3);
}
