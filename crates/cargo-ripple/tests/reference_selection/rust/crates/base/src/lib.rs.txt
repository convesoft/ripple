//! Ordinary code that `user` depends on.

pub mod arithmetic;
pub mod limits;
pub mod shapes;

#[macro_export]
macro_rules! step {
    () => {
        1
    };
}

#[test]
fn feature() {
    assert!(!cfg!(feature = "big"));
}
