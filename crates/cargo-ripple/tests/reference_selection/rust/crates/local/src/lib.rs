use std::cell::Cell;

thread_local! {
    static KEY: Cell<u8> = const { Cell::new(1) };
}

#[test]
fn reads() {
    assert_eq!(KEY.get(), 1);
}
