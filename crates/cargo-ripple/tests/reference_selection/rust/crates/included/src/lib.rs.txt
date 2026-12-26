include!("defs.in");

fn limit() -> u8 {
    LIMIT
}

#[test]
fn reads() {
    assert_eq!(limit(), 1);
}

#[test]
fn calls() {
    assert_eq!(one(), 1);
}
