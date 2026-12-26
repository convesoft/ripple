macro_rules! here {
    () => {
        line!()
    };
}
use here as format;

fn position() -> u32 {
    format!()
}

#[test]
fn reads() {
    assert_eq!(position(), 9);
}
