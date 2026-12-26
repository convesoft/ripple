//! Tests that read files when they run.

#[test]
fn table() {
    assert_eq!(std::fs::read_to_string("table.txt").unwrap(), "1");
}

#[test]
fn cases() {
    assert_eq!(std::fs::read_dir("cases").unwrap().count(), 1);
}

#[test]
fn shared() {
    let limit = std::fs::read_to_string("../../shared/limit.txt").unwrap();
    assert_eq!(limit, "1");
}
