//! Names no path, and reads a Rust file as text.

fn main() {
    let source = std::fs::read_to_string("src/table.rs").unwrap();
    let key = source.split(['{', '}']).nth(1).unwrap();
    let made = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("made.rs");
    std::fs::write(made, format!("const KEY: u8 = {};", key.trim())).unwrap();
}
