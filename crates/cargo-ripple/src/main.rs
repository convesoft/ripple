//! Placeholder for the `cargo ripple` command.

use std::process::ExitCode;

/// What the program prints until it has a first command.
fn notice() -> String {
    format!(
        "cargo-ripple {}: no command is implemented yet",
        env!("CARGO_PKG_VERSION")
    )
}

fn main() -> ExitCode {
    if let Some(error) = cargo_ripple::build::wrapper::exec_if_invoked() {
        eprintln!("cargo-ripple: cannot run the compiler: {error}");
        return ExitCode::FAILURE;
    }
    if let Some(error) = cargo_ripple::collection::runner::exec_if_invoked() {
        eprintln!("cargo-ripple: cannot run the test: {error}");
        return ExitCode::FAILURE;
    }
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
