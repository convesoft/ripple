/** The installed package gives the same reports as the CLI for the same workspace. */

import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import path from "node:path";
import { after, before, test } from "node:test";

import type { RunOptions } from "../src/index.ts";
import {
  appears,
  type Consumer,
  installPacked,
  isRunning,
  native,
  remove,
  type Ripple,
  scratchDirectory,
  withParents,
  Workspace,
  write,
} from "./support.ts";

let scratch: string;
let consumer: Consumer;
let ripple: Ripple;
let workspace: Workspace;
let options: RunOptions & { output: "ignore"; cwd: string };

before(() => {
  scratch = scratchDirectory();
  consumer = installPacked(scratch);
  ripple = consumer.load();
  workspace = new Workspace(scratch);
  options = { cwd: workspace.directory, env: workspace.env, output: "ignore" };
});

after(() => remove(scratch));

/** The report without the time, which differs between two calls. */
function timeless(report: unknown): unknown {
  return JSON.parse(JSON.stringify(report), (key, value) =>
    key === "at" || key === "age_seconds" ? 0 : value,
  );
}

/** Both callers must agree on the report, and the CLI exits with this status. */
function same(
  result:
    { kind: "report"; report: { outcome: string } } | { kind: "process-error"; error: unknown },
  cli: { report: unknown; status: number | null },
  exitStatus: number,
): void {
  assert.equal(result.kind, "report", JSON.stringify(result));
  assert(result.kind === "report");
  assert.deepEqual(timeless(result.report), timeless(cli.report));
  assert.equal(cli.status, exitStatus);
}

const cli = (...args: string[]) => workspace.cli(consumer.executable, ...args);
const baselineFile = () => path.join(workspace.directory, "target/ripple/baseline.sqlite");

// @mara verifies ADR-NODE-API
// @mara verifies REQ-NODE-API
test("identifies the packaged build through import and require", () => {
  const result = ripple.capabilitiesSync();
  same(result, cli("capabilities", "--json"), 0);
  const script =
    "import { capabilitiesSync } from '@convesoft/ripple'; console.log(JSON.stringify(capabilitiesSync()));";
  const printed = execFileSync(process.execPath, ["--input-type=module", "-e", script], {
    cwd: consumer.directory,
    encoding: "utf8",
  });
  assert.deepEqual(JSON.parse(printed), result);
});

// @mara verifies ADR-NODE-API
test("declares both platform packages in exactly its own version", () => {
  const identified = ripple.capabilitiesSync();
  assert(identified.kind === "report" && identified.report.outcome === "success");
  const version = identified.report.release;
  const api = consumer.manifest("ripple");
  assert.equal(api.version, version);
  assert.deepEqual(api.optionalDependencies, {
    "@convesoft/ripple-linux-arm64-gnu": version,
    "@convesoft/ripple-linux-x64-gnu": version,
  });
  const platform = consumer.manifest(native);
  assert.equal(platform.name, `@convesoft/${native}`);
  assert.equal(platform.version, version);
  assert.deepEqual([platform.os, platform.cpu, platform.libc], [
    ["linux"],
    [process.arch],
    ["glibc"],
  ]);
  assert.deepEqual([api.engines, platform.engines], [{ node: ">=26" }, { node: ">=26" }]);
});

// The tests below run in order. Each starts from the baseline that an earlier one left.

// @mara verifies ADR-NODE-API
// @mara verifies REQ-NODE-API
test("agrees with the CLI without a baseline", async () => {
  same(ripple.statusSync(options), cli("status", "--json"), 0);

  const selected = ripple.selectSync(options);
  same(selected, cli("select", "--json"), 4);
  assert(selected.kind === "report" && selected.report.outcome === "no-safe-selection");
  assert.equal(selected.report.cause, "missing-baseline");
  same(await ripple.select(options), cli("select", "--json"), 4);

  // The full suite runs.
  const ran = await ripple.run(options);
  same(ran, cli("run", "--json"), 0);
  assert(ran.kind === "report" && ran.report.outcome === "success");
  assert.equal(ran.report.selection, "full-suite");
  assert.equal(ran.report.executed, 2);

  const refused = await ripple.collect({ ...options, mode: "diff" });
  same(refused, cli("collect", "--diff", "--json"), 2);
  assert(refused.kind === "report" && refused.report.outcome === "refused");
  assert.equal(refused.report.cause, "missing-baseline");
});

// @mara verifies ADR-NODE-API
// @mara verifies REQ-NODE-API
test("agrees with the CLI after a collection", async () => {
  const collected = await ripple.collect({ ...options, mode: "full" });
  assert(
    collected.kind === "report" && collected.report.outcome === "success",
    JSON.stringify(collected),
  );
  assert.equal(collected.report.result, "new-coverage");
  same(await ripple.collect({ ...options, mode: "full" }), cli("collect", "--full", "--json"), 0);
  same(await ripple.collect({ ...options, mode: "diff" }), cli("collect", "--diff", "--json"), 0);

  const status = ripple.statusSync(options);
  same(status, cli("status", "--json"), 0);
  assert(status.kind === "report" && status.report.outcome === "success");
  assert.equal(status.report.state, "usable");

  // An empty selection is an answer, and it starts no test.
  const selected = ripple.selectSync(options);
  same(selected, cli("select", "--json"), 0);
  assert(selected.kind === "report" && selected.report.outcome === "success");
  assert.deepEqual(selected.report.tests, []);
  const ran = await ripple.run(options);
  same(ran, cli("run", "--json"), 0);
  assert(ran.kind === "report" && ran.report.outcome === "success");
  assert.equal(ran.report.executed, 0);
});

// @mara verifies ADR-NODE-API
// @mara verifies REQ-BUILD-DIRECTORY
test("collects in the build directory of the caller", async () => {
  // It starts with a hyphen, but it is no option.
  const buildDir = "-build/../target/-build";
  const directory = path.join(workspace.directory, "target/-build");
  const start = path.join(workspace.directory, "-build");
  mkdirSync(start);
  const file = path.join(directory, "tool-1.0/tool");
  write(path.dirname(file), { tool: "of the caller" });
  const collected = await ripple.collect({ ...options, mode: "full", buildDir });
  same(collected, cli("collect", "--full", "--json", `--build-dir=${buildDir}`), 0);
  assert.equal(readFileSync(file, "utf8"), "of the caller");
  assert(readdirSync(directory).includes("debug"));
  rmSync(directory, { recursive: true });
  rmSync(start, { recursive: true });

  const refused = await ripple.collect({ ...options, mode: "diff", buildDir: "target" });
  same(refused, cli("collect", "--diff", "--json", "--build-dir=target"), 2);
  assert(refused.kind === "report" && refused.report.outcome === "refused");
  assert.equal(refused.report.cause, "unusable-build-dir");
});

// @mara verifies ADR-NODE-API
// @mara verifies REQ-NODE-API
test("agrees with the CLI on a failed test and streams its output", async () => {
  workspace.edit("-> u8 { 1 }", "-> u8 { 3 }");
  const selected = ripple.selectSync(options);
  same(selected, cli("select", "--json"), 0);
  assert(selected.kind === "report" && selected.report.outcome === "success");
  assert.deepEqual(
    selected.report.tests.map(({ test }) => test),
    ["reads"],
  );
  assert.deepEqual(await ripple.select(options), selected);

  const chunks: Uint8Array[] = [];
  const ran = await ripple.run({ ...options, output: (chunk) => chunks.push(chunk) });
  same(ran, cli("run", "--json"), 3);
  assert(ran.kind === "report" && ran.report.outcome === "tests-failed");
  assert.deepEqual(ran.report.failed, [{ package: "app", binary: "app::api", test: "reads" }]);
  assert.match(Buffer.concat(chunks).toString(), /output of a test/);

  // The checkout has an edit that is not committed.
  const refused = await ripple.collect({ ...options, mode: "full" });
  same(refused, cli("collect", "--full", "--json"), 2);
  assert(refused.kind === "report" && refused.report.outcome === "refused");
  assert.equal(refused.report.cause, "dirty-checkout");
  assert.equal(refused.report.failure.previous_baseline, "intact");

  workspace.commit();
  same(await ripple.collect({ ...options, mode: "diff" }), cli("collect", "--diff", "--json"), 3);
});

// @mara verifies ADR-NODE-API
// @mara verifies REQ-NODE-API
test("agrees with the CLI on a change that needs the full suite", async () => {
  workspace.edit();
  writeFileSync(path.join(workspace.directory, "shared.txt"), "2");
  const selected = ripple.selectSync(options);
  same(selected, cli("select", "--json"), 4);
  assert(selected.kind === "report" && selected.report.outcome === "no-safe-selection");
  assert(selected.report.cause === "unbounded-change");
  assert(
    selected.report.changes.some(
      ({ path, effect }) => path === "shared.txt" && effect === "unbounded",
    ),
  );

  const ran = await ripple.run(options);
  same(ran, cli("run", "--json"), 0);
  assert(ran.kind === "report" && ran.report.outcome === "success");
  assert.equal(ran.report.selection, "full-suite");
  assert.equal(ran.report.executed, 2);

  writeFileSync(path.join(workspace.directory, "shared.txt"), "1");
  const release = { ...options, nextestArgs: ["--cargo-profile", "release"] };
  const args = ["--json", "--", "--cargo-profile", "release"];
  const status = ripple.statusSync(release);
  same(status, cli("status", ...args), 0);
  assert(status.kind === "report" && status.report.outcome === "success");
  assert.equal(status.report.state, "incompatible");
  same(ripple.selectSync(release), cli("select", ...args), 4);
});

// @mara verifies ADR-NODE-API
// @mara verifies REQ-NODE-API
test("agrees with the CLI on errors and requests that it cannot parse", async () => {
  // A name that starts with a hyphen is no option.
  writeFileSync(path.join(workspace.directory, "-text"), "no baseline");
  const unreadable = { ...options, baseline: "-text" };
  const status = ripple.statusSync(unreadable);
  same(status, cli("status", "--json", "--baseline=-text"), 1);
  assert(status.kind === "report" && status.report.outcome === "error");
  assert(status.report.state === "unreadable");
  assert.equal(status.report.problem, "not-a-baseline");
  same(ripple.selectSync(unreadable), cli("select", "--json", "--baseline=-text"), 1);
  same(await ripple.select(unreadable), cli("select", "--json", "--baseline=-text"), 1);
  same(await ripple.run(unreadable), cli("run", "--json", "--baseline=-text"), 1);
  remove(path.join(workspace.directory, "-text"));

  const bad = { ...options, nextestArgs: ["--profile"] };
  const usage = ripple.statusSync(bad);
  same(usage, cli("status", "--json", "--", "--profile"), 1);
  assert(usage.kind === "report" && usage.report.report === "usage");
  same(await ripple.select(bad), cli("select", "--json", "--", "--profile"), 1);
  same(await ripple.run(bad), cli("run", "--json", "--", "--profile"), 1);
});

// @mara verifies ADR-NODE-API
test("leaves no tool of a cancelled selection behind", async () => {
  workspace.edit("{ 1 }", "{ 5 }");
  const blocked = path.join(scratch, "blocked-build");
  const before = readFileSync(baselineFile());
  const controller = new AbortController();
  const env = { ...workspace.env, BLOCK_BUILD: blocked };
  const selecting = ripple.select({ ...options, env, signal: controller.signal });
  // The build script, Cargo, nextest, and Ripple.
  const tools = withParents(Number(await appears(blocked)));
  assert(tools.length >= 4, String(tools));
  controller.abort();
  const result = await selecting;
  assert.deepEqual(tools.filter(isRunning), []);
  assert(result.kind === "report" && result.report.outcome === "error", JSON.stringify(result));
  assert.match(result.report.failure.reason, /SIGTERM stopped the selection/);
  assert.deepEqual(readFileSync(baselineFile()), before);

  const late = await ripple.select({ ...options, signal: controller.signal });
  assert(late.kind === "process-error" && late.error.code === "cancelled");
});

// @mara verifies ADR-NODE-API
test("stops the tools after an abort and reports what Ripple says", async () => {
  workspace.edit("{ 2 }", "{ 4 }");
  const blocked = path.join(scratch, "blocked");
  const before = readFileSync(baselineFile());
  const controller = new AbortController();
  const env = { ...workspace.env, BLOCK: blocked };
  const running = ripple.run({ ...options, env, signal: controller.signal });
  const process = Number(await appears(blocked));
  controller.abort();
  const result = await running;
  assert(result.kind === "report" && result.report.outcome === "error", JSON.stringify(result));
  assert.match(result.report.failure.reason, /SIGTERM stopped the run/);
  assert(!existsSync(`/proc/${process}`), "the test still runs");
  assert.deepEqual(readFileSync(baselineFile()), before);
  assert.deepEqual(workspace.temporaryFiles(), []);

  const late = await ripple.run({ ...options, signal: controller.signal });
  assert(late.kind === "process-error" && late.error.code === "cancelled");
});
