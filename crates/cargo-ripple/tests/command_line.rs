//! Runs the real executable and reads its result as another program would.

use std::fs::File;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::process::{Command, Output};

use cargo_ripple::baseline;
use cargo_ripple::capabilities::capabilities;
use serde_json::{Value, json};

const RIPPLE: &str = env!("CARGO_BIN_EXE_cargo-ripple");

/// Run in an empty directory, without a workspace or baseline.
fn run(program: impl AsRef<Path>, args: &[&str]) -> Output {
    let directory = tempfile::tempdir().unwrap();
    let output = Command::new(program.as_ref())
        .args(args)
        .current_dir(&directory)
        .output()
        .unwrap();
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
            "operations": ["capabilities"],
            "features": [],
            "formats": {
                "database": baseline::FORMAT_VERSION,
                "exit_status": 1,
                "reports": { "capabilities": 1, "usage": 1 },
            },
        })
    );
}

// @mara verifies ADR-BUILD-IDENTIFIER
// @mara verifies REQ-CAPABILITIES
#[test]
fn the_identifier_follows_the_build_and_not_the_way_it_was_started() {
    let build = |program: &Path| {
        result(&run(program, &["capabilities", "--json"]))["build"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let expected = build(Path::new(RIPPLE));

    let directory = tempfile::tempdir().unwrap();
    let link = directory.path().join("link");
    symlink(RIPPLE, &link).unwrap();
    assert_eq!(build(&link), expected);
    let shim = directory.path().join("shim");
    std::fs::write(&shim, format!("#!/bin/sh\nexec '{RIPPLE}' \"$@\"\n")).unwrap();
    std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(build(&shim), expected);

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
    for args in [&["ripple", "--help"][..], &["capabilities", "--help"]] {
        let output = run(RIPPLE, args);
        assert_eq!(output.status.code(), Some(0));
        let help = text(&output.stdout);
        assert!(help.contains("Usage: cargo ripple"), "{help}");
        assert!(help.contains("Examples:"), "{help}");
    }
}

/// A caller must not take a lost result for a success.
// @mara verifies REQ-EXIT-STATUS
#[test]
fn a_result_that_cannot_be_written_is_an_error() {
    let output = Command::new(RIPPLE)
        .args(["capabilities", "--json"])
        .stdout(File::options().write(true).open("/dev/full").unwrap())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(text(&output.stderr).contains("cannot write the result"));
}
