//! Generates code from a variable.

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-env-changed=REFERENCE_KEY");
    let key = std::env::var("REFERENCE_KEY").unwrap_or("1".into());
    let made = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("made.rs");
    std::fs::write(made, format!("const KEY: u8 = {};", key.trim())).unwrap();
}
