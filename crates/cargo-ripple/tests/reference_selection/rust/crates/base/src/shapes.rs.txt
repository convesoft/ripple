pub trait Size {
    fn size(&self) -> u8 {
        1
    }
}

pub struct Square;

impl Size for Square {}

#[test]
fn sizes() {
    assert_eq!(Square.size(), 1);
}
