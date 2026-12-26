#[track_caller]
fn here() -> u32 {
    std::panic::Location::caller().line()
}

fn position() -> u32 {
    here()
}

#[test]
fn reads() {
    assert_eq!(position(), 7);
}
