//! Runs the real executable and reads its result as another program would.

use std::fmt::Write as _;
use std::fs::{File, Permissions};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::process::{Command, Output};

use cargo_ripple::baseline;
use cargo_ripple::capabilities::capabilities;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const RIPPLE: &str = env!("CARGO_BIN_EXE_cargo-ripple");

/// Starts the executable as a version manager would.
const SHIM: &str = "#!/bin/sh\nexec \"$RIPPLE\" \"$@\"\n";

/// Run in an empty directory, without a workspace or baseline.
fn run(program: impl AsRef<Path>, args: &[&str]) -> Output {
    run_command(Command::new(program.as_ref()).args(args))
}

fn run_command(command: &mut Command) -> Output {
    let directory = tempfile::tempdir().unwrap();
    let output = command.current_dir(&directory).output().unwrap();
    let left = std::fs::read_dir(&directory).unwrap().count();
    assert_eq!(left, 0, "the command wrote files");
    output
}

/// Standard output must hold one JSON value and nothing else.
fn result(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap()
}

fn text(bytes: &[u8]) -> &str {
    std::str::from_utf8(bytes).unwrap()
}

// @mara verifies REQ-CAPABILITIES
// @mara verifies REQ-FORMAT-VERSIONS
// @mara verifies REQ-JSON
#[test]
fn capabilities_are_one_versioned_result_without_a_baseline() {
    let output = run(RIPPLE, &["ripple", "capabilities", "--json"]);
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(text(&output.stderr), "");
    let mut result = result(&output);
    let build = result.as_object_mut().unwrap().remove("build").unwrap();
    let digits = build.as_str().unwrap().strip_prefix("sha256:").unwrap();
    assert!(digits.len() == 64 && digits.bytes().all(|byte| byte.is_ascii_hexdigit()));
    assert_eq!(
        result,
        json!({
            "report": "capabilities",
            "version": 1,
            "outcome": "success",
            "release": env!("CARGO_PKG_VERSION"),
            "operations": ["capabilities", "collect", "run", "select", "status"],
            "features": ["child-coverage"],
            "formats": {
                "configuration": 1,
                "database": baseline::FORMAT_VERSION,
                "exit_status": 1,
                "reports": {
                    "capabilities": 1,
                    "collect": 1,
                    "run": 1,
                    "select": 1,
                    "status": 1,
                    "usage": 1,
                },
            },
        })
    );
}

// @mara verifies ADR-BUILD-IDENTIFIER
// @mara verifies REQ-CAPABILITIES
#[test]
fn the_identifier_follows_the_build_and_not_the_way_it_was_started() {
    let build = |output: &Output| result(output)["build"].as_str().unwrap().to_owned();
    let args = ["capabilities", "--json"];
    // Computed here, so that an identifier of anything but the bytes fails.
    let mut expected = String::from("sha256:");
    for byte in Sha256::digest(std::fs::read(RIPPLE).unwrap()) {
        write!(expected, "{byte:02x}").unwrap();
    }
    assert_eq!(build(&run(RIPPLE, &args)), expected);

    // The apostrophe stands for any checkout path that a shell would misread.
    let directory = tempfile::tempdir().unwrap();
    let checkout = directory.path().join("developer's build");
    std::fs::create_dir(&checkout).unwrap();
    let link = checkout.join("cargo-ripple");
    symlink(RIPPLE, &link).unwrap();
    assert_eq!(build(&run(&link, &args)), expected);
    let shim = directory.path().join("shim");
    std::fs::write(&shim, SHIM).unwrap();
    std::fs::set_permissions(&shim, Permissions::from_mode(0o755)).unwrap();
    let output = run_command(Command::new(&shim).args(args).env("RIPPLE", &link));
    assert_eq!(build(&output), expected);

    // This test is another executable with the same release of the library.
    let own = capabilities();
    let own = own.content().unwrap();
    assert_eq!(own.release, env!("CARGO_PKG_VERSION"));
    assert_ne!(own.build, expected);
}

// @mara verifies ADR-RESULT-OUTCOME
// @mara verifies REQ-JSON
// @mara verifies REQ-EXIT-STATUS
#[test]
fn an_invalid_request_is_one_usage_result_with_status_1() {
    for (args, named) in [
        (&["ripple", "colect", "--json"][..], "colect"),
        (&["--json", "capabilities", "--fast"], "--fast"),
        (&["ripple", "--json"], "subcommand"),
    ] {
        let output = run(RIPPLE, args);
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        let mut result = result(&output);
        let failure = result.as_object_mut().unwrap().remove("failure").unwrap();
        assert_eq!(
            result,
            json!({ "report": "usage", "version": 1, "outcome": "invalid-request" })
        );
        let reason = failure["reason"].as_str().unwrap();
        assert!(reason.contains(named), "{reason}");
        assert!(!reason.contains("Usage:"), "{reason}");
        assert!(failure["recovery"].as_str().unwrap().contains("--help"));
        assert_eq!(failure["previous_baseline"], "unverified");
    }
}

#[test]
fn people_get_text_and_errors_on_standard_error() {
    let output = run(RIPPLE, &["ripple", "capabilities"]);
    assert_eq!(output.status.code(), Some(0));
    assert!(text(&output.stdout).contains(env!("CARGO_PKG_VERSION")));

    // An argument after `--` does not ask for JSON.
    for args in [&["ripple"][..], &["colect"], &["colect", "--", "--json"]] {
        let output = run(RIPPLE, args);
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        assert_eq!(text(&output.stdout), "");
        assert!(text(&output.stderr).contains("cargo ripple --help"));
    }
}

#[test]
fn help_shows_examples_for_the_command_and_its_subcommand() {
    for args in [
        &["ripple", "--help"][..],
        &["capabilities", "--help"],
        &["run", "--help"],
        &["select", "--help"],
    ] {
        let output = run(RIPPLE, args);
        assert_eq!(output.status.code(), Some(0));
        let help = text(&output.stdout);
        assert!(help.contains("Usage: cargo ripple"), "{help}");
        assert!(help.contains("Examples:"), "{help}");
    }
}

// @mara verifies REQ-CAPABILITIES
#[test]
fn an_unreadable_executable_is_an_error_with_a_fitting_recovery() {
    let directory = tempfile::tempdir().unwrap();
    let program = directory.path().join("cargo-ripple");
    std::fs::copy(RIPPLE, &program).unwrap();
    std::fs::set_permissions(&program, Permissions::from_mode(0o111)).unwrap();
    if std::fs::File::open(&program).is_ok() {
        // A privileged user reads the file anyway, so there is no failure to report.
        return;
    }
    let output = run(&program, &["capabilities", "--json"]);
    assert_eq!(output.status.code(), Some(1));
    let result = result(&output);
    assert_eq!(result["outcome"], "error");
    let recovery = result["failure"]["recovery"].as_str().unwrap();
    assert!(recovery.contains("read permission"), "{recovery}");
    assert!(!recovery.contains("/proc"), "{recovery}");
}

/// A caller must not take a lost result for a success.
// @mara verifies REQ-EXIT-STATUS
#[test]
fn a_result_that_cannot_be_written_is_an_error() {
    let full = || File::options().write(true).open("/dev/full").unwrap();
    // Writing to this descriptor fails with EBADF, which `std::io::Stdout` ignores.
    let read_only = || File::open("/dev/null").unwrap();
    for args in [
        &["capabilities", "--json"][..],
        &["capabilities"],
        &["--help"],
    ] {
        for (name, stdout) in [("full", full()), ("read-only", read_only())] {
            let output = Command::new(RIPPLE)
                .args(args)
                .stdout(stdout)
                .output()
                .unwrap();
            assert_eq!(output.status.code(), Some(1), "{args:?} {name}");
            assert!(text(&output.stderr).contains("cannot write the result"));
        }
    }
}

/// The file accepts a limited number of bytes, so the write can end anywhere in the result.
// @mara verifies ADR-RESULT-OUTCOME
// @mara verifies REQ-EXIT-STATUS
#[test]
fn a_result_cut_short_agrees_with_the_exit_status() {
    // POSIX counts this limit in blocks of 512 bytes. Without the trap, a signal ends Ripple.
    const LIMITED: &str = "trap '' XFSZ; ulimit -f 8; exec \"$@\"";
    const LIMIT: usize = 8 * 512;
    let whole = run(RIPPLE, &["capabilities", "--json"]).stdout;
    let object = whole.strip_suffix(b"\n").unwrap();

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("result");
    for (room, status) in [(object.len() - 1, 1), (object.len(), 0), (whole.len(), 0)] {
        let used = LIMIT - room;
        std::fs::write(&path, vec![b' '; used]).unwrap();
        let output = Command::new("/bin/sh")
            .args(["-c", LIMITED, "sh", RIPPLE, "capabilities", "--json"])
            .stdout(File::options().append(true).open(&path).unwrap())
            .output()
            .unwrap();
        let written = std::fs::read(&path).unwrap().split_off(used);
        assert_eq!(written, whole[..room], "{room} bytes");
        assert_eq!(output.status.code(), Some(status), "{room} bytes");
        let parsed = serde_json::from_slice::<Value>(&written);
        assert_eq!(parsed.is_ok(), status == 0, "{room} bytes");
    }
}
