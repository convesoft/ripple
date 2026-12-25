//! The `cargo ripple` command. It parses arguments and prints the report that the library builds.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::path::PathBuf;
use std::process::ExitCode;

use cargo_ripple::capabilities::capabilities;
use cargo_ripple::collect::{Collected, Mode, collect};
use cargo_ripple::nextest::Nextest;
use cargo_ripple::report::{Content, Report, Usage};
use cargo_ripple::run::run;
use cargo_ripple::select::select;
use cargo_ripple::status::status;
use clap::{ArgGroup, Parser, Subcommand};

/// Run only the tests a change affects.
#[derive(Debug, Parser)]
#[command(
    name = "cargo-ripple",
    bin_name = "cargo ripple",
    version,
    arg_required_else_help = false,
    after_help = "Examples:\n  \
        cargo ripple capabilities\n  \
        cargo ripple capabilities --json\n  \
        cargo ripple collect --full\n  \
        cargo ripple collect --diff\n  \
        cargo ripple run\n  \
        cargo ripple select\n  \
        cargo ripple status"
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
    /// Run the suite with coverage and store what each test ran as the baseline
    #[command(group = ArgGroup::new("mode").args(["full", "diff"]).required(true))]
    #[command(after_help = "Examples:\n  \
        Collect the whole suite:\n    \
        cargo ripple collect --full\n  \
        Refresh only the tests that the changes since then affect:\n    \
        cargo ripple collect --diff\n  \
        Use a directory that already holds files the tests look for beside a program:\n    \
        cargo ripple collect --full --build-dir target/coverage\n  \
        Collect a suite with a feature and read the result in a script:\n    \
        cargo ripple collect --full --json -- --features slow | jq -r .result")]
    Collect {
        /// Run every eligible test and replace the whole baseline
        #[arg(long)]
        full: bool,
        /// Run the affected tests and keep the stored coverage of the others
        #[arg(long)]
        diff: bool,
        /// Store the baseline in this file [default: target/ripple/baseline.sqlite in the workspace]
        #[arg(long, value_name = "PATH")]
        baseline: Option<PathBuf>,
        /// Build the instrumented programs in this directory, such as `<PATH>/debug/<program>`. It
        /// must belong to this checkout alone, outside the checkout or below its target directory
        /// [default: a directory below target/ripple whose name can change]
        #[arg(long, value_name = "PATH")]
        build_dir: Option<PathBuf>,
        /// The options for nextest that choose the suite, such as its features and profile
        #[arg(last = true, value_name = "NEXTEST_ARGS")]
        nextest_args: Vec<OsString>,
    },
    /// Run the tests that the changes since the baseline affect, without collecting coverage
    #[command(after_help = "Examples:\n  \
        Run the affected tests:\n    \
        cargo ripple run\n  \
        Run them for a suite with a feature and list the failed tests in a script:\n    \
        cargo ripple run --json -- --features slow | jq -r '.failed[].test'\n\n\
        Without a safe selection, this runs the full suite and says why. Exit status 3 means that a \
        test failed.")]
    Run {
        /// Compare with this file [default: target/ripple/baseline.sqlite in the workspace]
        #[arg(long, value_name = "PATH")]
        baseline: Option<PathBuf>,
        /// The options for nextest that choose the suite, such as its features and profile
        #[arg(last = true, value_name = "NEXTEST_ARGS")]
        nextest_args: Vec<OsString>,
    },
    /// List the tests that the changes since the baseline affect, without running them
    #[command(after_help = "Examples:\n  \
        Show the affected tests and why each is selected:\n    \
        cargo ripple select\n  \
        List the affected tests of a suite with a feature in a script:\n    \
        cargo ripple select --json -- --features slow | jq -r '.tests[].test'\n\n\
        Exit status 4 means that no safe selection exists. Run the full suite then.")]
    Select {
        /// Compare with this file [default: target/ripple/baseline.sqlite in the workspace]
        #[arg(long, value_name = "PATH")]
        baseline: Option<PathBuf>,
        /// The options for nextest that choose the suite, such as its features and profile
        #[arg(last = true, value_name = "NEXTEST_ARGS")]
        nextest_args: Vec<OsString>,
    },
    /// Inspect the baseline and whether it fits, without building or running tests
    #[command(after_help = "Examples:\n  \
        Explain why the baseline does not fit:\n    \
        cargo ripple status\n  \
        Read the state for a suite with a feature in a script:\n    \
        cargo ripple status --json -- --features slow | jq -r .state")]
    Status {
        /// Inspect this file [default: target/ripple/baseline.sqlite in the workspace]
        #[arg(long, value_name = "PATH")]
        baseline: Option<PathBuf>,
        /// The options for nextest that choose the suite, such as its features and profile
        #[arg(last = true, value_name = "NEXTEST_ARGS")]
        nextest_args: Vec<OsString>,
    },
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
            // The parser accepts exactly one of the two modes.
            Command::Collect {
                full: _,
                diff,
                baseline,
                build_dir,
                nextest_args,
            } => match request(nextest_args) {
                Ok(nextest) => {
                    let mode = if diff { Mode::Diff } else { Mode::Full };
                    let report = collect(&nextest, baseline.as_deref(), build_dir.as_deref(), mode);
                    print_collected(&report, cli.json)
                }
                Err(usage) => print(&usage, cli.json),
            },
            Command::Run {
                baseline,
                nextest_args,
            } => match request(nextest_args) {
                Ok(nextest) => print(&run(&nextest, baseline.as_deref()), cli.json),
                Err(usage) => print(&usage, cli.json),
            },
            Command::Select {
                baseline,
                nextest_args,
            } => match request(nextest_args) {
                Ok(nextest) => print(&select(&nextest, baseline.as_deref()), cli.json),
                Err(usage) => print(&usage, cli.json),
            },
            Command::Status {
                baseline,
                nextest_args,
            } => match request(nextest_args) {
                Ok(nextest) => print(&status(&nextest, baseline.as_deref()), cli.json),
                Err(usage) => print(&usage, cli.json),
            },
        },
        // Help and the version are not errors.
        Err(message) if !message.use_stderr() => {
            deliver(message.render().to_string().trim_end()).map(|()| ExitCode::SUCCESS)
        }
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

/// The suite that nextest would run here with these arguments. Nothing reads a workspace before
/// they are checked.
fn request(mut args: Vec<OsString>) -> Result<Nextest, Report<Usage>> {
    let filters = args
        .iter()
        .position(|arg| arg == "--")
        .unwrap_or(args.len());
    let filter_args = args.split_off(filters);
    let cargo = std::env::var_os("CARGO").map(|cargo| ("CARGO".into(), Some(cargo)));
    let nextest = Nextest {
        // Relative paths in the arguments then keep their meaning.
        working_directory: std::env::current_dir().unwrap_or_else(|_| ".".into()),
        // Cargo names itself when it starts a subcommand.
        environment: cargo.into_iter().collect(),
        common_args: args,
        filter_args,
    };
    match nextest.check() {
        Ok(()) => Ok(nextest),
        Err(error) => Err(Usage::invalid(
            error.to_string(),
            "Give each option for nextest as `cargo nextest run --help` describes it.".into(),
        )),
    }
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

/// Print the report of a collection. If that fails, the error tells whether the baseline is new.
// @mara implements ADR-COLLECT-REPORT
fn print_collected(report: &Report<Collected>, json: bool) -> io::Result<ExitCode> {
    print(report, json).map_err(|error| {
        match report.content().and_then(Collected::published) {
            Some(file) => io::Error::new(
                error.kind(),
                format!("{error}. The collection succeeded, and the new baseline was published at {file}"),
            ),
            None => error,
        }
    })
}

/// Print a report and return its exit status.
// @mara implements REQ-JSON
fn print<C: Content>(report: &Report<C>, json: bool) -> io::Result<ExitCode> {
    if json {
        deliver(&serde_json::to_string(report)?)?;
    } else {
        if let Some(content) = report.content() {
            deliver(&content.to_string())?;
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
    Ok(ExitCode::from(report.outcome().exit_status()))
}

/// Write a result and its newline to standard output.
///
/// The result counts as delivered once its last byte is written, even if the newline is lost.
/// Any earlier end leaves an incomplete JSON object and an error. So a caller that can parse the
/// object also gets the exit status of its outcome. If the two still disagree, for example because
/// a signal ended Ripple or the storage lost the data later, trust the exit status.
// @mara implements ADR-RESULT-OUTCOME
fn deliver(result: &str) -> io::Result<()> {
    // `Stdout` reports success when the descriptor is not open for writing. `File` does not.
    let mut stdout = File::from(io::stdout().as_fd().try_clone_to_owned()?);
    let line = format!("{result}\n");
    let mut written = 0;
    while written < result.len() {
        match stdout.write(&line.as_bytes()[written..]) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(length) => written += length,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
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
