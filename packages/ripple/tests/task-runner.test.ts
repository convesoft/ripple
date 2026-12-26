/**
 * The workflow of a task runner such as nx-rust: it puts the baseline into a cache key, selects
 * once for a group of crates, runs nextest itself, and keeps one JUnit report for each crate.
 */

import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { afterAll, beforeAll, beforeEach, test } from "vitest";

import type { InspectOptions, SelectedTest, SelectReport } from "../src/index.ts";
import {
  installPacked,
  remove,
  type Ripple,
  scratchDirectory,
  Workspace,
  write,
} from "./support.ts";

const MATH = `\
/// \`\`\`
/// assert_eq!(math::double(1), 2);
/// \`\`\`
pub fn double(x: u8) -> u8 { x * 2 }
/// Only the program of \`tool\` calls it.
pub fn triple(x: u8) -> u8 { x * 3 }
#[cfg(feature = "extra")]
pub fn extra() {}
#[test] fn doubles() { assert_eq!(double(2), 4); }
`;
const manifest = (name: string, rest = "") =>
  `[package]\nname = "${name}"\nversion = "0.1.0"\nedition = "2024"\n${rest}`;
const FILES = {
  "Cargo.toml": '[workspace]\nmembers = ["app", "math", "tool", "whole"]\nresolver = "3"\n',
  "app/Cargo.toml": manifest("app", '[dependencies]\nmath = { path = "../math" }\n'),
  "app/build.rs": "fn main() {}\n",
  "app/src/lib.rs": "pub fn four() -> u8 { math::double(2) }\n",
  "app/tests/api.rs":
    "#[test] fn doubles() { assert_eq!(app::four(), 4); }\n#[test] fn other() {}\n",
  "math/Cargo.toml": manifest("math", "[features]\nextra = []\n"),
  "math/src/lib.rs": MATH,
  "tool/Cargo.toml": manifest("tool", '[dependencies]\nmath = { path = "../math" }\n'),
  "tool/src/main.rs": 'fn main() { println!("{}", math::triple(1)); }\n',
  "tool/tests/cli.rs":
    '#[test] fn prints() {\n    let output = std::process::Command::new(env!("CARGO_BIN_EXE_tool")).output().unwrap();\n    assert_eq!(output.stdout, b"3\\n");\n}\n',
  // Its tests always run in full, so it opts out of the selection.
  "whole/Cargo.toml": manifest("whole"),
  "whole/src/lib.rs": "#[test] fn runs() {}\n",
};

let scratch: string;
let ripple: Ripple;
let workspace: Workspace;
let options: InspectOptions & { cwd: string; nextestArgs: string[]; output: "ignore" };

beforeAll(async () => {
  scratch = scratchDirectory();
  ripple = installPacked(scratch).load();
  workspace = new Workspace(scratch);
  write(workspace.directory, FILES);
  assert.equal(cargo("generate-lockfile", "--offline").status, 0);
  workspace.commit();
  options = {
    cwd: workspace.directory,
    env: workspace.env,
    nextestArgs: ["--workspace", "--locked"],
    output: "ignore",
  };
  await collect();
});
beforeEach(() => write(workspace.directory, FILES));
afterAll(() => remove(scratch));

function cargo(...args: string[]) {
  return spawnSync("cargo", args, { cwd: workspace.directory, env: workspace.env, encoding: "utf8" });
}

async function collect(...more: string[]): Promise<string> {
  const nextestArgs = [...options.nextestArgs, ...more];
  const result = await ripple.collect({ ...options, nextestArgs, mode: "full" });
  assert(result.kind === "report" && result.report.outcome === "success", JSON.stringify(result));
  return result.report.identity;
}

/** What the runner knows when it computes the cache key of a task. */
function cacheKey(): string {
  const result = ripple.statusSync(options);
  assert(result.kind === "report" && result.report.outcome === "success", JSON.stringify(result));
  return result.report.state === "usable" ? `affected:${result.report.identity}` : "full";
}

function select(...nextestArgs: string[]): SelectReport {
  const all = nextestArgs.length > 0 ? nextestArgs : options.nextestArgs;
  const result = ripple.selectSync({ ...options, nextestArgs: all });
  assert(result.kind === "report" && result.report.report === "select", JSON.stringify(result));
  return result.report;
}

function selected(report: SelectReport): readonly SelectedTest[] {
  assert(report.outcome === "success", JSON.stringify(report));
  return report.tests;
}

const names = (tests: readonly SelectedTest[]) => tests.map((t) => `${t.binary} ${t.test}`).sort();

function edit(before: string, after: string): void {
  writeFileSync(path.join(workspace.directory, "math/src/lib.rs"), MATH.replace(before, after));
}

/** A tool configuration that sends nextest's report to a file of this name. */
function reportTo(name: string): { config: string; junit: string } {
  const junit = path.join(scratch, `${name}.xml`);
  const config = path.join(scratch, `${name}.toml`);
  writeFileSync(config, `[profile.default.junit]\npath = ${JSON.stringify(junit)}\n`);
  return { config, junit };
}

function reported(junit: string): string[] {
  const cases = readFileSync(junit, "utf8").matchAll(/<testcase name="([^"]+)" classname="([^"]+)"/g);
  return [...cases].map(([, name, binary]) => `${binary} ${name}`).sort();
}

// @mara verifies REQ-BASELINE-IDENTITY
// @mara verifies REQ-NODE-API
test("a baseline replaced at the same commit changes the key", async () => {
  const key = cacheKey();
  assert.match(key, /^affected:/);
  assert.equal(`affected:${await collect()}`, key);

  await collect("--features", "math/extra");
  const report = select();
  assert(report.outcome === "no-safe-selection" && report.cause === "incompatible-baseline");
  assert.notEqual(`affected:${report.identity}`, key);
  assert.deepEqual(report.reasons.map(({ input }) => input), ["features"]);
  assert.equal(cacheKey(), "full");

  assert.equal(`affected:${await collect()}`, key);
});

// @mara verifies REQ-SELECTION-REPORT
test("one selection serves a group of crates, with its own report for each", () => {
  edit("x * 2", "x + x");
  const key = cacheKey();
  const report = select();
  const tests = selected(report);
  assert(report.outcome === "success");
  assert.equal(`affected:${report.identity}`, key);
  assert.deepEqual(names(tests), ["app::api doubles", "math doubles"]);

  const { config, junit } = reportTo("group");
  const plan = tests.map((t) => `(binary_id(=${t.binary}) & test(=${t.test}))`);
  const packages = [...new Set(tests.map((t) => t.package)), "whole"].flatMap((p) => ["-p", p]);
  const filter = [...plan, "package(whole)"].join(" | ");
  const args = ["nextest", "run", "--locked", `--tool-config-file=runner:${config}`, "-E", filter];
  const run = cargo(...args, ...packages);
  assert.equal(run.status, 0, run.stderr);

  assert.deepEqual(reported(junit), ["app::api doubles", "math doubles", "whole runs"]);
});

// @mara verifies REQ-CONTEXT
// @mara verifies REQ-NODE-API
test("each run can write its report to a path of its own", async () => {
  edit("x * 2", "x + x");
  const expected = ["app::api doubles", "math doubles"];
  for (const name of ["first", "second"]) {
    const { config, junit } = reportTo(name);
    const nextestArgs = [...options.nextestArgs, `--tool-config-file=runner:${config}`];
    const result = await ripple.run({ ...options, nextestArgs });
    assert(result.kind === "report" && result.report.outcome === "success", JSON.stringify(result));
    assert.equal(result.report.selection, "tests");
    assert.deepEqual(names(result.report.tests), expected);
    assert.equal(result.report.executed, expected.length);
    assert.deepEqual(reported(junit), expected);
  }
});

// @mara verifies REQ-SELECTION-REPORT
test("a function that only a started program calls selects the test that starts it", () => {
  edit("x * 3", "x + x + x");
  assert.deepEqual(names(selected(select())), ["tool::cli prints"]);
});

// @mara verifies REQ-SELECTION-REPORT
test("one crate is selected with a filterset, since other packages are another build", () => {
  edit("x * 2", "x + x");
  const alone = select("--locked", "-p", "app");
  assert(alone.outcome === "no-safe-selection" && alone.cause === "incompatible-baseline");
  assert.deepEqual(alone.reasons.map(({ input }) => input), ["packages"]);

  const filtered = select(...options.nextestArgs, "-E", "package(app)");
  assert.deepEqual(names(selected(filtered)), ["app::api doubles"]);
});

test("doctests run beside the selection and leave the baseline as it is", () => {
  const key = cacheKey();
  assert.deepEqual(selected(select()), []);
  const doctests = cargo("test", "--doc", "--locked", "-p", "math");
  assert.equal(doctests.status, 0, doctests.stderr);
  assert.match(doctests.stdout, /1 passed/);
  assert.equal(cacheKey(), key);
});
