//! A path rule of the workspace matches every file here and names only `hosts`.

#[test]
fn reads() {
    assert_eq!(include_str!("value.txt"), "1");
}

#[test]
fn hosts() {}
