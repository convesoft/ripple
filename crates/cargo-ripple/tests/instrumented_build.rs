//! Builds disposable workspaces with the real Cargo, nextest and LLVM tools. Nothing reaches the
//! network or the developer's Cargo home.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use cargo_ripple::PackageName;
use cargo_ripple::build::{ArtifactId, BuildConfig, BuildOptions, BuildOutput};
use cargo_ripple::nextest::TestBinaryId;

struct Project {
    _scratch: tempfile::TempDir,
    base: PathBuf,
    environment: BTreeMap<OsString, OsString>,
}

impl Project {
    /// `base` holds the workspace, Cargo's home and anything outside the workspace.
    fn new() -> Self {
        let scratch = tempfile::tempdir().unwrap();
        let base = scratch.path().canonicalize().unwrap();
        // Drop what the outer Cargo and nextest set, except the choice of toolchain.
        let mut environment: BTreeMap<_, _> = std::env::vars_os()
            .filter(|(name, _)| {
                let name = name.to_string_lossy();
                name == "CARGO"
                    || !["CARGO", "NEXTEST", "RUSTC", "RUSTFLAGS", "LLVM_", "GIT_"]
                        .iter()
                        .any(|prefix| name.starts_with(prefix))
            })
            .collect();
        environment.insert("CARGO_HOME".into(), base.join("cargo-home").into());
        environment.insert("WRAPPER_LOG".into(), base.join("wrapper.log").into());
        let project = Self {
            _scratch: scratch,
            base,
            environment,
        };
        project.write("wrapper.log", "");
        project
    }

    fn write(&self, path: &str, content: &str) {
        let path = self.base.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    /// A compiler wrapper that records each crate and whether it got the coverage flag.
    fn wrapper(&self, path: &str, label: &str) {
        let script = format!(
            r#"#!/bin/sh
name= previous= coverage=plain
for arg in "$@"; do
    [ "$previous" = --crate-name ] && name=$arg
    [ "$arg" = instrument-coverage ] && coverage=coverage
    previous=$arg
done
echo "{label} $name $coverage" >> "$WRAPPER_LOG"
exec "$@"
"#
        );
        self.write(path, &script);
        let permissions = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(self.base.join(path), permissions).unwrap();
    }

    /// Take the recorded `label crate coverage` lines, without Cargo's compiler probes.
    fn compiled(&self) -> BTreeSet<String> {
        let log = std::fs::read_to_string(self.base.join("wrapper.log")).unwrap();
        self.write("wrapper.log", "");
        log.lines()
            .filter(|line| !line.contains(" ___ ") && !line.contains("  "))
            .map(str::to_owned)
            .collect()
    }

    fn options(&self) -> BuildOptions {
        BuildOptions {
            directory: self.base.join("ws"),
            environment: self.environment.clone(),
            manifest_path: None,
            global_args: vec!["--offline".into()],
            ripple: env!("CARGO_BIN_EXE_cargo-ripple").into(),
        }
    }

    fn prepare(&self) -> BuildConfig {
        BuildConfig::prepare(self.options()).unwrap()
    }

    /// Run a program in the workspace with the project's environment.
    fn run(&self, program: impl Into<PathBuf>, args: &[&str]) -> String {
        let mut command = Command::new(program.into());
        command
            .args(args)
            .current_dir(self.base.join("ws"))
            .env_clear()
            .envs(&self.environment);
        succeed(command)
    }

    fn cargo(&self, args: &[&str]) -> String {
        let cargo = self.environment.get(&OsString::from("CARGO")).unwrap();
        self.run(cargo, args)
    }
}

fn succeed(mut command: Command) -> String {
    let output = command.output().unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{command:?}\n{stderr}");
    String::from_utf8(output.stdout).unwrap()
}

fn package(name: &str, rest: &str) -> String {
    format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n{rest}")
}

fn lines(expected: &[&str]) -> BTreeSet<String> {
    expected.iter().map(|line| (*line).to_owned()).collect()
}

fn executable<'a>(output: &'a BuildOutput, id: &ArtifactId) -> &'a Path {
    let mut matches = output.artifacts.iter().filter(|found| found.id == *id);
    let found = matches.next().expect("the build reports the artifact");
    assert!(matches.next().is_none());
    &found.path
}

/// A member and a path dependency outside the workspace, a vendored crate, a registry crate and
/// a Git repository. In the repository, `relay` uses `bridge`, which uses the patched `shape`.
/// `adapter` uses the vendored `vend`.
fn mixed_workspace() -> Project {
    let project = Project::new();
    let base = project.base.display().to_string();

    project.write("git/Cargo.toml", "[workspace]\nmembers = [\"*\"]\n");
    project.write("git/lone/Cargo.toml", &package("lone", ""));
    project.write("git/lone/src/lib.rs", "pub fn lone() -> u32 { 1 }");
    project.write(
        "git/bridge/Cargo.toml",
        &package("bridge", "[dependencies]\nshape = \"0.1\"\n"),
    );
    // This compiles the generic function from `shape` into `bridge`.
    project.write(
        "git/bridge/src/lib.rs",
        "pub fn bridge() -> u32 { shape::area(2u32) }",
    );
    project.write(
        "git/relay/Cargo.toml",
        &package(
            "relay",
            "[dependencies]\nbridge = { path = \"../bridge\" }\n",
        ),
    );
    project.write(
        "git/relay/src/lib.rs",
        "pub fn relay() -> u32 { bridge::bridge() }",
    );
    project.write(
        "git/adapter/Cargo.toml",
        &package("adapter", "[dependencies]\nvend = \"0.1\"\n"),
    );
    project.write(
        "git/adapter/src/lib.rs",
        "pub fn adapter() -> u32 { vend::vend() }",
    );
    let git = |args: &[&str]| {
        let mut command = Command::new("git");
        command
            .args([
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@example.invalid",
            ])
            .args(args)
            .current_dir(project.base.join("git"))
            .env_clear()
            .envs(&project.environment)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1");
        succeed(command)
    };
    git(&["init", "--quiet"]);
    git(&["add", "."]);
    git(&["commit", "--quiet", "--message=init"]);

    project.write("vendor/vend/Cargo.toml", &package("vend", ""));
    project.write("vendor/vend/src/lib.rs", "pub fn vend() -> u32 { 1 }");
    project.write("vendor/vend/.cargo-checksum.json", r#"{"files":{}}"#);

    project.write("reg-0.1.0/Cargo.toml", &package("reg", ""));
    project.write("reg-0.1.0/src/lib.rs", "pub fn reg() -> u32 { 1 }");
    let archive = format!("{base}/registry/reg-0.1.0.crate");
    std::fs::create_dir_all(project.base.join("registry")).unwrap();
    let mut tar = Command::new("tar");
    tar.args(["czf", &archive, "-C", &base, "reg-0.1.0"]);
    succeed(tar);
    let mut sum = Command::new("sha256sum");
    sum.arg(&archive);
    let checksum = succeed(sum)[..64].to_owned();
    project.write(
        "registry/index/3/r/reg",
        &format!(
            r#"{{"name":"reg","vers":"0.1.0","deps":[],"cksum":"{checksum}","features":{{}},"yanked":false}}"#
        ),
    );

    project.write("shape/Cargo.toml", &package("shape", ""));
    project.write(
        "shape/src/lib.rs",
        "pub fn area<T: Into<u32>>(side: T) -> u32 {\n    let side = side.into();\n    side * side\n}\n",
    );

    project.wrapper("ws/tools/wrap", "config");
    project.write(
        "ws/.cargo/config.toml",
        &format!(
            r#"[build]
rustc-wrapper = "tools/wrap"
build-dir = "{base}/shared-build"
[source.crates-io]
replace-with = "vendored"
[source.vendored]
directory = "{base}/vendor"
[registries.mirror]
index = "sparse+https://registry.invalid/"
[source.mirror]
registry = "sparse+https://registry.invalid/"
replace-with = "local"
[source.local]
local-registry = "{base}/registry"
"#
        ),
    );
    project.write(
        "ws/Cargo.toml",
        &format!(
            "[workspace]\nmembers = [\"app\"]\nresolver = \"3\"\n\
             [patch.crates-io]\nshape = {{ path = \"{base}/shape\" }}\n"
        ),
    );
    project.write(
        "ws/app/Cargo.toml",
        &package(
            "app",
            &format!(
                "[lib]\ncrate-type = [\"rlib\", \"cdylib\"]\n[dependencies]\n\
                 lone = {{ git = \"file://{base}/git\" }}\n\
                 adapter = {{ git = \"file://{base}/git\" }}\n\
                 relay = {{ git = \"file://{base}/git\" }}\n\
                 reg = {{ version = \"0.1\", registry = \"mirror\" }}\n\
                 vend = \"0.1\"\n"
            ),
        ),
    );
    project.write(
        "ws/app/build.rs",
        r#"fn main() {
    let out = std::env::var("OUT_DIR").unwrap();
    std::fs::write(format!("{out}/generated.rs"), "pub fn generated() -> u32 { 1 }").unwrap();
}"#,
    );
    project.write(
        "ws/app/src/lib.rs",
        r#"include!(concat!(env!("OUT_DIR"), "/generated.rs"));
include!("../../shared parts/extra.rs");
mod nested;
pub fn total() -> u32 {
    generated() + extra() + nested::nested() + lone::lone() + relay::relay() + adapter::adapter() + reg::reg() + vend::vend()
}
"#,
    );
    project.write("ws/app/src/nested.rs", "pub fn nested() -> u32 { 1 }");
    project.write("ws/app/src/unused.rs", "not compiled");
    project.write("ws/shared parts/extra.rs", "pub fn extra() -> u32 { 1 }");
    project.write(
        "ws/app/src/main.rs",
        "fn main() { println!(\"{}\", app::total()); }",
    );
    project.write(
        "ws/app/tests/totals.rs",
        "#[test]\nfn adds_up() { assert_eq!(app::total(), 11); }\n",
    );
    // Later commands run offline and need the Git checkout.
    project.cargo(&["fetch"]);
    project
}

fn app_executable() -> ArtifactId {
    ArtifactId::Executable {
        package: PackageName("app".into()),
        target: "app".into(),
    }
}

// @mara verifies REQ-INSTRUMENTATION
#[test]
fn local_code_and_its_dependents_receive_coverage_flags() {
    let project = mixed_workspace();
    let config = project.prepare();
    let output = config.build(["--workspace"]).unwrap();

    // Every line comes from the user's wrapper, so it also ran for each crate.
    assert_eq!(
        project.compiled(),
        lines(&[
            "config adapter coverage",
            "config app coverage",
            "config bridge coverage",
            "config build_script_build coverage",
            "config lone plain",
            "config reg plain",
            "config relay coverage",
            "config shape coverage",
            "config totals coverage",
            "config vend coverage",
        ])
    );

    // The flags produce a profile and a coverage map for the generic compiled into `bridge`.
    let app = executable(&output, &app_executable());
    let profile = project.base.join("app.profraw");
    let mut run = Command::new(app);
    run.env("LLVM_PROFILE_FILE", &profile);
    assert_eq!(succeed(run), "11\n");
    let sysroot = project.run("rustc", &["--print=sysroot"]);
    let host = project.run("rustc", &["--print=host-tuple"]);
    let tools = Path::new(sysroot.trim())
        .join("lib/rustlib")
        .join(host.trim())
        .join("bin");
    let merged = project.base.join("app.profdata");
    let mut merge = Command::new(tools.join("llvm-profdata"));
    merge.arg("merge").arg(&profile).arg("-o").arg(&merged);
    succeed(merge);
    let mut export = Command::new(tools.join("llvm-cov"));
    export
        .args(["export", "--format=lcov", "--instr-profile"])
        .arg(&merged)
        .arg(app);
    let report = succeed(export);
    let shape = project.base.join("shape/src/lib.rs");
    let record = report
        .split("end_of_record")
        .find(|record| record.contains(&format!("SF:{}\n", shape.display())))
        .expect("the report covers shape");
    assert!(record.contains("DA:3,1\n"), "{record}");
    assert!(!report.contains("lone"));
}

// @mara verifies REQ-INSTRUMENTATION
#[test]
fn the_source_index_keeps_local_inputs_and_omits_generated_files() {
    let project = mixed_workspace();
    let config = project.prepare();
    let expected: BTreeSet<PathBuf> = [
        "shape/src/lib.rs",
        "vendor/vend/src/lib.rs",
        "ws/app/build.rs",
        "ws/app/src/lib.rs",
        "ws/app/src/main.rs",
        "ws/app/src/nested.rs",
        "ws/app/tests/totals.rs",
        "ws/shared parts/extra.rs",
    ]
    .iter()
    .map(|path| project.base.join(path))
    .collect();
    assert_eq!(config.build(["--workspace"]).unwrap().sources, expected);

    // Cargo compiles nothing the second time, and the index stays complete.
    project.compiled();
    assert_eq!(config.build(["--workspace"]).unwrap().sources, expected);
    assert_eq!(project.compiled(), BTreeSet::new());
}

// @mara verifies REQ-INSTRUMENTATION
#[test]
fn an_instrumented_build_leaves_ordinary_builds_alone() {
    let project = mixed_workspace();
    let ordinary = ["test", "--offline", "--no-run", "--message-format=json"];
    project.cargo(&ordinary);
    let app = project.base.join("ws/target/debug/app");
    let before = std::fs::read(&app).unwrap();
    let files = || {
        let listed = project.run(
            "find",
            &[".", "-path", "./target", "-prune", "-o", "-print"],
        );
        listed.lines().map(str::to_owned).collect::<BTreeSet<_>>()
    };
    let checkout = files();
    project.compiled();

    let config = project.prepare();
    let output = config.build(["--workspace"]).unwrap();
    assert!(project.compiled().contains("config app coverage"));
    assert_ne!(executable(&output, &app_executable()), app);
    // Instrumented build scripts must not leave profiles in the source tree.
    assert_eq!(files(), checkout);

    // A test that starts Cargo passes on the wrapper but not the directories.
    let instrumented = config.command(["build"]);
    let wrapper = instrumented
        .get_envs()
        .find(|(name, _)| *name == "RUSTC_WRAPPER")
        .and_then(|(_, value)| value)
        .unwrap();
    std::fs::write(
        project.base.join("ws/app/src/nested.rs"),
        "pub fn nested() -> u32 { 2 }",
    )
    .unwrap();
    let mut nested = Command::new(&project.environment[&OsString::from("CARGO")]);
    nested
        .args(["build", "--offline"])
        .current_dir(project.base.join("ws"))
        .env_clear()
        .envs(&project.environment)
        .env("RUSTC_WRAPPER", wrapper);
    succeed(nested);
    assert_eq!(project.compiled(), lines(&["config app plain"]));

    project.write("ws/app/src/nested.rs", "pub fn nested() -> u32 { 1 }");
    project.cargo(&ordinary);
    project.compiled();
    let messages = project.cargo(&ordinary);
    assert!(messages.contains(r#""fresh":true"#));
    assert!(!messages.contains(r#""fresh":false"#));
    assert_eq!(project.compiled(), BTreeSet::new());
    assert_eq!(std::fs::read(&app).unwrap(), before);
}

// @mara verifies REQ-INSTRUMENTATION
#[test]
fn nextest_reuses_the_build_and_reports_the_same_binaries() {
    let project = mixed_workspace();
    let config = project.prepare();
    let output = config.build(["--workspace"]).unwrap();
    project.compiled();

    let mut list = config.command(["nextest", "list"]);
    list.args(["--workspace", "--message-format=json"]);
    let list: serde_json::Value = serde_json::from_str(&succeed(list)).unwrap();
    let listed: BTreeSet<(String, PathBuf)> = list["rust-suites"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(id, suite)| {
            let path = suite["binary-path"].as_str().unwrap();
            (id.clone(), path.into())
        })
        .collect();
    let built: BTreeSet<(String, PathBuf)> = output
        .artifacts
        .iter()
        .filter_map(|artifact| match &artifact.id {
            ArtifactId::Test(TestBinaryId { nextest_id, .. }) => {
                Some((nextest_id.clone(), artifact.path.clone()))
            }
            ArtifactId::Executable { .. } => None,
        })
        .collect();
    assert_eq!(built, listed);
    let ids: Vec<&str> = built.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(ids, ["app", "app::bin/app", "app::totals"]);
    assert!(
        output
            .shared_libraries
            .iter()
            .any(|file| file.ends_with("libapp.so"))
    );

    let mut run = config.command(["nextest", "run"]);
    run.arg("--workspace");
    succeed(run);
    assert_eq!(project.compiled(), BTreeSet::new());
}

// @mara verifies REQ-INSTRUMENTATION
#[test]
fn each_way_to_configure_a_compiler_wrapper_still_works() {
    let mut project = Project::new();
    project.write("ws/Cargo.toml", &package("tiny", ""));
    project.write("ws/src/lib.rs", "");
    for name in [
        "included",
        "file",
        "variable",
        "option",
        "override",
        "workspace",
    ] {
        project.wrapper(&format!("ws/tools/{name}"), name);
    }
    let build = |project: &Project, config: Option<&str>| {
        let mut options = project.options();
        if let Some(setting) = config {
            options
                .global_args
                .extend(["--config".into(), setting.into()]);
        }
        BuildConfig::prepare(options)
            .unwrap()
            .build([""; 0])
            .unwrap();
        project.compiled()
    };
    assert_eq!(build(&project, None), BTreeSet::new());

    // Each step adds a setting that takes precedence over the previous ones.
    project.write(
        "ws/.cargo/more.toml",
        "build.rustc-wrapper = \"tools/included\"\n",
    );
    project.write("ws/.cargo/config.toml", "include = [\"more.toml\"]\n");
    assert_eq!(build(&project, None), lines(&["included tiny coverage"]));

    project.write(
        "ws/.cargo/config.toml",
        "include = [\"more.toml\"]\nbuild.rustc-wrapper = \"tools/file\"\n",
    );
    assert_eq!(build(&project, None), lines(&["file tiny coverage"]));

    let environment = &mut project.environment;
    environment.insert("CARGO_BUILD_RUSTC_WRAPPER".into(), "tools/variable".into());
    assert_eq!(build(&project, None), lines(&["variable tiny coverage"]));

    let option = Some("build.rustc-wrapper='tools/option'");
    assert_eq!(build(&project, option), lines(&["option tiny coverage"]));

    let environment = &mut project.environment;
    environment.insert("RUSTC_WRAPPER".into(), "tools/override".into());
    assert_eq!(build(&project, option), lines(&["override tiny coverage"]));

    // An empty value disables the wrapper. Cargo adds the workspace wrapper itself.
    let environment = &mut project.environment;
    environment.insert("RUSTC_WRAPPER".into(), "".into());
    environment.insert("RUSTC_WORKSPACE_WRAPPER".into(), "tools/workspace".into());
    assert_eq!(build(&project, option), lines(&["workspace tiny coverage"]));
}

#[test]
fn a_failed_build_is_an_error() {
    let project = Project::new();
    project.write("ws/Cargo.toml", &package("broken", ""));
    project.write("ws/src/lib.rs", "fn broken() -> u32 {}");
    let error = project.prepare().build([""; 0]).unwrap_err();
    assert!(error.to_string().contains("build failed"), "{error}");
}
