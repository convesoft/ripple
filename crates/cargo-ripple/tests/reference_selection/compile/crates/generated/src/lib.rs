include!(concat!(env!("OUT_DIR"), "/made.rs"));

#[test]
fn reads() {
    assert_eq!(KEY, 1);
}
