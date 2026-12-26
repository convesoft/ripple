//! Generates code from a file of another package.

fn main() {
    println!("cargo::rerun-if-changed=../generator/key.txt");
    let key = std::fs::read_to_string("../generator/key.txt").unwrap();
    let made = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("made.rs");
    std::fs::write(made, format!("const KEY: u8 = {};", key.trim())).unwrap();
}
