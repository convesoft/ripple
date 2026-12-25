//! The `cargo ripple` command. It parses arguments and prints the report that the library builds.

use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::process::ExitCode;

use cargo_ripple::capabilities::capabilities;
use cargo_ripple::report::{Content, Report, Usage};
use clap::{Parser, Subcommand};

/// Run only the tests a change affects.
#[derive(Debug, Parser)]
#[command(
    name = "cargo-ripple",
    bin_name = "cargo ripple",
    version,
    arg_required_else_help = false,
    after_help = "Examples:\n  \
        cargo ripple capabilities\n  \
        cargo ripple capabilities --json"
)]
struct Cli {
    /// Print one JSON result to standard output
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Identify this build and the features and formats it supports
    #[command(after_help = "Examples:\n  \
        Show the build for people:\n    \
        cargo ripple capabilities\n  \
        Read the build identifier in a script:\n    \
        cargo ripple capabilities --json | jq -r .build")]
    Capabilities,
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
    let args = arguments(std::env::args_os());
    let printed = match Cli::try_parse_from(&args) {
        Ok(cli) => match cli.command {
            Command::Capabilities => print(&capabilities(), cli.json),
        },
        // Help and the version are not errors.
        Err(message) if !message.use_stderr() => message.print().map(|()| ExitCode::SUCCESS),
        Err(error) => print(&usage(&error), asks_for_json(&args)),
    };
    printed.unwrap_or_else(|error| {
        // `eprintln!` would panic if standard error is closed too.
        let _ = writeln!(
            io::stderr(),
            "cargo-ripple: cannot write the result: {error}"
        );
        ExitCode::FAILURE
    })
}

/// Cargo passes the name of the subcommand as the first argument. Other callers do not.
fn arguments(args: impl Iterator<Item = OsString>) -> Vec<OsString> {
    let mut args: Vec<_> = args.collect();
    if args.get(1).is_some_and(|arg| arg == "ripple") {
        args.remove(1);
    }
    args
}

/// Whether a request that failed to parse still asked for JSON.
fn asks_for_json(args: &[OsString]) -> bool {
    args.iter()
        .take_while(|arg| *arg != OsStr::new("--"))
        .any(|arg| arg == "--json")
}

fn usage(error: &clap::Error) -> Report<Usage> {
    let message = error.render().to_string();
    // The usage and the pointer to the help follow the reason.
    let reason = ["\n\nUsage:", "\n\nFor more information"]
        .iter()
        .filter_map(|end| message.find(end))
        .min()
        .map_or(message.as_str(), |end| &message[..end]);
    let reason = reason.trim().trim_start_matches("error: ");
    Usage::invalid(
        reason.to_owned(),
        "Run `cargo ripple --help` for the commands and options.".into(),
    )
}

/// Print a report and return its exit status.
// @mara implements REQ-JSON
fn print<C: Content>(report: &Report<C>, json: bool) -> io::Result<ExitCode> {
    let mut stdout = io::stdout().lock();
    if json {
        let line = serde_json::to_string(report)?;
        writeln!(stdout, "{line}")?;
    } else {
        if let Some(content) = report.content() {
            writeln!(stdout, "{content}")?;
        }
        if let Some(failure) = report.failure() {
            writeln!(
                io::stderr(),
                "cargo-ripple: {}\n{}",
                failure.reason,
                failure.recovery
            )?;
        }
    }
    stdout.flush()?;
    Ok(ExitCode::from(report.outcome().exit_status()))
}

#[cfg(test)]
mod tests {
    use super::Cli;
    use cargo_ripple::capabilities::OPERATIONS;
    use clap::CommandFactory;

    // @mara verifies REQ-CAPABILITIES
    #[test]
    fn the_advertised_operations_are_the_commands() {
        let cli = Cli::command();
        cli.clone().debug_assert();
        let commands: Vec<_> = cli.get_subcommands().map(clap::Command::get_name).collect();
        assert_eq!(commands, OPERATIONS);
    }
}
