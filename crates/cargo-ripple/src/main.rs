//! `cargo ripple`: runs only the tests a change affects. Nothing is implemented yet.

use std::process::ExitCode;

/// What the program prints until it has a first command.
fn notice() -> String {
    format!(
        "cargo-ripple {}: no command is implemented yet",
        env!("CARGO_PKG_VERSION")
    )
}

fn main() -> ExitCode {
    eprintln!("{}", notice());
    ExitCode::from(2)
}

#[cfg(test)]
mod tests {
    use super::notice;

    #[test]
    fn the_notice_names_the_version() {
        assert!(notice().contains(env!("CARGO_PKG_VERSION")));
    }
}
