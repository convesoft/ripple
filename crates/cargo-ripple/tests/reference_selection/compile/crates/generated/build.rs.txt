//! Generates code with a function of another package.

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    let key = generator::key().to_string();
    let made = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("made.rs");
    std::fs::write(made, format!("const KEY: u8 = {};", key.trim())).unwrap();
}
