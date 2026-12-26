pub fn increment(value: u8) -> u8 {
    value + 1
}

pub fn halve(value: u8) -> u8 {
    value / 2
}

pub fn position() -> u32 {
    line!()
}

#[test]
fn increments() {
    assert_eq!(increment(1), 2);
}

#[test]
fn halves() {
    assert_eq!(halve(4), 2);
}

#[test]
fn positions() {
    assert_eq!(position(), 10);
}
