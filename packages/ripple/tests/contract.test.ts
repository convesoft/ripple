/**
 * What the installed package makes of everything that a process can do. A shell script stands for
 * the executable, since the real one does not crash or print another version on request.
 */

import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import {
  chmodSync,
  copyFileSync,
  existsSync,
  mkdtempSync,
  readFileSync,
  statSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { createRequire } from "node:module";
import path from "node:path";
import { afterAll, beforeAll, test } from "vitest";

import type { ProcessError, Result } from "../src/index.ts";
import {
  appears,
  Consumer,
  installPacked,
  native,
  pack,
  remove,
  type Ripple,
  scratchDirectory,
  write,
} from "./support.ts";

type Json = Record<string, unknown>;
interface Sample {
  exit_status: number;
  report: Json & { report: string };
}

const samples: Sample[] = JSON.parse(
  readFileSync(
    path.join(import.meta.dirname, "../../../crates/cargo-ripple/tests/reports.json"),
    "utf8",
  ),
);

let scratch: string;
let installed: Consumer;
/** Prints `$OUT` and exits with `$STATUS`. */
let printer: Ripple;

beforeAll(() => {
  scratch = scratchDirectory();
  installed = installPacked(scratch, "api");
  printer = script('cat "$OUT"; exit "$STATUS"');
});

afterAll(() => remove(scratch));

function script(text: string): Ripple {
  return installed.withScript(mkdtempSync(path.join(scratch, "script-")), text).load();
}

/** What the package makes of this output and exit status. An object is printed as JSON. */
async function answer(command: string, output: unknown, status: number): Promise<Result<unknown>> {
  const isRaw = typeof output === "string" || output instanceof Uint8Array;
  writeFileSync(path.join(scratch, "output"), isRaw ? output : JSON.stringify(output));
  const env = { ...process.env, OUT: path.join(scratch, "output"), STATUS: String(status) };
  switch (command) {
    case "capabilities":
      // This one takes no environment.
      Object.assign(process.env, { OUT: env.OUT, STATUS: env.STATUS });
      return printer.capabilitiesSync();
    case "select":
      return printer.selectSync({ env });
    case "run":
      return printer.run({ env });
    case "collect":
      return printer.collect({ env, mode: "full" });
    default:
      return printer.statusSync({ env });
  }
}

function code(result: Result<unknown>): ProcessError["code"] {
  assert.equal(result.kind, "process-error", JSON.stringify(result));
  assert(result.kind === "process-error");
  assert.notEqual(result.error.message, "");
  return result.error.code;
}

/** Every object in a report, with the way to it. */
function* objects(value: unknown, at = "report"): Generator<[string, Json]> {
  if (typeof value !== "object" || value === null) return;
  if (!Array.isArray(value)) yield [at, value as Json];
  for (const [key, entry] of Object.entries(value)) yield* objects(entry, `${at}.${key}`);
}

// The samples come from the Rust types, so this fails if the two languages disagree.
// @mara verifies ADR-NODE-API
// @mara verifies REQ-JSON
test("accepts every variant of every report", async () => {
  assert.deepEqual([...new Set(samples.map(({ report }) => report.report))].sort(), [
    "capabilities",
    "collect",
    "run",
    "select",
    "status",
    "usage",
  ]);
  for (const { report, exit_status } of samples) {
    const result = await answer(report.report, report, exit_status);
    assert.deepEqual(result, { kind: "report", report }, JSON.stringify(result));
  }
});

// @mara verifies ADR-NODE-API
test("rejects a report with an unknown field, a missing field, or an unknown code", async () => {
  // The largest report of each name has the most fields.
  const size = ({ report }: Sample) => JSON.stringify(report).length;
  const largest = new Map(
    samples.toSorted((a, b) => size(a) - size(b)).map((sample) => [sample.report.report, sample]),
  );
  for (const { report, exit_status } of largest.values()) {
    for (const [at] of objects(report)) {
      const changed = structuredClone(report);
      const found = [...objects(changed)].find(([place]) => place === at);
      // The versions of the formats can have any name.
      if (!found || at.endsWith(".reports")) continue;
      found[1].surprise = 1;
      assert.equal(code(await answer(report.report, changed, exit_status)), "malformed-report", at);
      delete found[1].surprise;
      // The first two are optional in an error. Without one of the others, this is no report.
      const optional = ["identity", "changes", "report", "version"];
      const name = Object.keys(found[1]).findLast((name) => !optional.includes(name));
      delete found[1][name!];
      assert.equal(code(await answer(report.report, changed, exit_status)), "malformed-report", at);
    }
    const changed = { ...report, outcome: "surprise" };
    assert.equal(code(await answer(report.report, changed, exit_status)), "malformed-report");
  }
});

// @mara verifies ADR-NODE-API
test("rejects fields that Ripple never reports together", async () => {
  const test = { package: "app", binary: "app::api", test: "reads" };
  const reason = { input: "path-base", baseline: "", current: "app", explanation: "moved" };
  const find = (name: string, matches: (report: Json) => boolean): Sample => {
    const found = samples.find(({ report }) => report.report === name && matches(report));
    assert(found, `no sample of ${name}`);
    return found;
  };
  const isEmpty = (value: unknown) => Array.isArray(value) && value.length === 0;
  const unselected = ({ outcome, changes, selection }: Json) =>
    outcome === "error" && changes !== undefined && selection === undefined;
  const ran = (outcome: string) => (report: Json) =>
    report.outcome === outcome && report.selection === "tests";
  const refreshed = (outcome: string) => (report: Json) =>
    report.outcome === outcome && !isEmpty(report.fallback_paths) && isEmpty(report.reasons);
  const cases: [Sample, Json][] = [
    // Ripple has the identity of a baseline before it compares the inputs.
    [find("select", unselected), { identity: undefined }],
    [find("run", unselected), { identity: undefined }],
    // A failed test decides the outcome.
    [find("run", ran("success")), { failed: [test] }],
    [find("run", ran("success")), { missing: [test] }],
    [find("run", ran("error")), { failed: [test] }],
    [find("run", ran("tests-failed")), { failed: [] }],
    [find("run", unselected), { executed: 1 }],
    [find("collect", refreshed("success")), { reasons: [reason] }],
    [find("collect", refreshed("refused")), { reasons: [reason] }],
  ];
  for (const [{ report, exit_status }, change] of cases) {
    const result = await answer(report.report, { ...report, ...change }, exit_status);
    const place = `${report.report} ${report.outcome} ${JSON.stringify(change)}`;
    assert.equal(code(result), "malformed-report", place);
  }
});

// @mara verifies ADR-NODE-API
test("rejects a report with a byte that is not UTF-8", async () => {
  const isError = ({ report }: Sample) => report.outcome === "error";
  for (const name of ["status", "run"]) {
    const { report, exit_status } = samples.find(
      (sample) => sample.report.report === name && isError(sample),
    )!;
    const failure = { ...(report.failure as Json), reason: "cannot read a?b" };
    const text = JSON.stringify({ ...report, failure });
    const bytes = Buffer.from(text);
    bytes[bytes.indexOf("a?b") + 1] = 0xff;
    assert.equal(code(await answer(name, bytes, exit_status)), "no-report");
    // Ripple writes the replacement character itself for such a path.
    const replaced = await answer(name, text.replace("a?b", "a\ufffdb"), exit_status);
    assert.equal(replaced.kind, "report");
  }
});

// @mara verifies ADR-NODE-API
// @mara verifies REQ-FORMAT-VERSIONS
test("reports another version before it reads the data", async () => {
  for (const name of ["capabilities", "status", "select", "run", "collect", "usage"]) {
    const result = await answer(name, { report: name, version: 2, data: "new" }, 0);
    assert.equal(code(result), "unsupported-version");
    assert(result.kind === "process-error" && result.error.code === "unsupported-version");
    const { report, version, supported } = result.error;
    assert.deepEqual({ report, version, supported }, { report: name, version: 2, supported: 1 });
  }
});

// @mara verifies ADR-NODE-API
test("tells a process that failed from an answer", async () => {
  const missing = samples.find(({ report }) => report.state === "missing")!.report;
  assert.equal(code(await answer("status", "", 1)), "no-report");
  assert.equal(code(await answer("status", '{"report":"status","ver', 1)), "no-report");
  assert.equal(code(await answer("status", [], 0)), "no-report");
  assert.equal(code(await answer("select", missing, 0)), "malformed-report");
  assert.equal(code(await answer("status", missing, 1)), "status-mismatch");

  const crashing = script("kill -SEGV $$");
  for (const result of [crashing.statusSync(), await crashing.run()]) {
    assert.equal(code(result), "terminated");
    assert(result.kind === "process-error" && result.error.code === "terminated");
    assert.equal(result.error.signal, "SIGSEGV");
  }
  const cwd = path.join(scratch, "no-such-directory");
  for (const options of [{ cwd }, { nextestArgs: ["a\0b"] }]) {
    assert.equal(code(printer.statusSync(options)), "not-started");
    assert.equal(code(await printer.run(options)), "not-started");
  }
});

// @mara verifies ADR-NODE-API
test("names the package that a platform lacks", async () => {
  const arch = Object.getOwnPropertyDescriptor(process, "arch")!;
  // The API alone is installed here, so npm has skipped both executables.
  const ripple = installed.load();
  try {
    for (const name of ["x64", "arm64"]) {
      Object.defineProperty(process, "arch", { ...arch, value: name });
      const result = ripple.capabilitiesSync();
      assert.equal(code(result), "missing-executable");
      assert(result.kind === "process-error");
      assert.match(result.error.message, new RegExp(`@convesoft/ripple-linux-${name}-gnu`));
    }
    Object.defineProperty(process, "arch", { ...arch, value: "riscv64" });
    assert.equal(code(ripple.statusSync()), "unsupported-platform");
    assert.equal(code(await ripple.run()), "unsupported-platform");
  } finally {
    Object.defineProperty(process, "arch", arch);
  }
});

// @mara verifies ADR-NODE-API
test("runs only the executable of its own release", () => {
  const { version } = installed.manifest("ripple");
  const outer = installed.withoutExecutable(mkdtempSync(path.join(scratch, "outer-")));
  // Without an executable of its own, Node finds the one in the directory above.
  const inner = installed.withoutExecutable(path.join(outer.directory, "inner")).load();
  const started = path.join(scratch, "started");
  outer.addScript(`echo started > '${started}'`, "9.9.9");
  const result = inner.statusSync();
  assert.equal(code(result), "mismatched-executable");
  assert(result.kind === "process-error" && result.error.code === "mismatched-executable");
  assert.deepEqual([result.error.version, result.error.expected], ["9.9.9", version]);
  assert(!existsSync(started), "the executable of another release ran");

  outer.addScript(`echo started > '${started}'`, String(version));
  assert.equal(code(inner.statusSync()), "no-report");
  assert(existsSync(started));
});

// A link leads Node to the real directory of the source, so the executable belongs there.
// @mara verifies ADR-NODE-API
test("runs the matching executable from a linked source workspace", () => {
  const linked = Consumer.linked(mkdtempSync(path.join(scratch, "linked-")));
  const source = new Consumer(path.join(linked.directory, "source"));
  const started = path.join(scratch, "started-linked");
  const { version } = installed.manifest("ripple");
  source.addScript(`echo started > '${started}'`, String(version));
  assert.equal(code(linked.load().statusSync()), "no-report");
  assert(existsSync(started));

  source.addScript("exit 0", "9.9.9");
  const result = linked.load().statusSync();
  assert.equal(code(result), "mismatched-executable");
  assert(result.kind === "process-error" && result.error.code === "mismatched-executable");
  assert.deepEqual([result.error.version, result.error.expected], ["9.9.9", version]);
});

// @mara verifies ADR-NODE-API
test("starts nothing on a system without glibc", async () => {
  const started = path.join(scratch, "started-musl");
  const directory = mkdtempSync(path.join(scratch, "musl-"));
  const consumer = installed.withScript(directory, `echo started > '${started}'`);
  const getReport = Object.getOwnPropertyDescriptor(process.report, "getReport")!;
  // Node on musl reports no version of glibc.
  const value = () => ({ header: {} });
  Object.defineProperty(process.report, "getReport", { ...getReport, value });
  try {
    const ripple = consumer.load();
    for (const result of [ripple.statusSync(), await ripple.run()]) {
      assert.equal(code(result), "unsupported-platform");
      assert(result.kind === "process-error");
      assert.match(result.error.message, new RegExp(`linux-${process.arch} without glibc`));
    }
  } finally {
    Object.defineProperty(process.report, "getReport", getReport);
  }
  assert(!existsSync(started), "the executable for glibc ran");
});

// @mara verifies ADR-NODE-API
test("packs only a regular file and makes it executable", () => {
  const out = path.join(scratch, "platform");
  const binary = path.join(scratch, "binary");
  // Any program for this machine will do.
  copyFileSync("/bin/sh", binary);
  chmodSync(binary, 0o644);
  const link = path.join(scratch, "link");
  symlinkSync(binary, link);
  assert.throws(() => pack(native, out, link), /is no regular file/);
  assert.throws(() => pack(native, out, scratch), /is no regular file/);
  assert(!existsSync(out));

  const tarball = pack(native, out, binary);
  execFileSync("tar", ["-xf", tarball, "-C", out]);
  const packed = path.join(out, "package/bin/cargo-ripple");
  assert.equal(statSync(packed).mode & 0o777, 0o755);
  assert(readFileSync(packed).equals(readFileSync(binary)));
});

// @mara verifies ADR-NODE-API
test("reads a large report while the tools print a lot", async () => {
  const missing = samples.find(({ report }) => report.state === "missing")!.report;
  const baseline = "a".repeat(3_000_000);
  const large = { ...missing, baseline };
  const result = await answer("status", large, 0);
  assert.deepEqual(result, { kind: "report", report: large });

  const env = { ...process.env, REPORT: path.join(scratch, "report") };
  const loud = script('head -c 3000000 /dev/zero >&2; cat "$REPORT"; exit 1');
  for (const command of ["select", "run"] as const) {
    const failed = samples.find(
      ({ report }) => report.report === command && report.outcome === "error",
    )!;
    write(scratch, { report: JSON.stringify(failed.report) });
    let length = 0;
    const ended = await loud[command]({ env, output: (chunk) => (length += chunk.length) });
    assert.deepEqual(ended, { kind: "report", report: failed.report });
    assert.equal(length, 3_000_000);
  }

  // A process that outlives Ripple keeps standard error open.
  const leaving = script('sleep 60 > /dev/null & echo $! > "$REPORT.pid"; cat "$REPORT"; exit 1');
  const started = Date.now();
  assert.equal((await leaving.run({ env, output: () => {} })).kind, "report");
  assert(Date.now() - started < 30_000);
  process.kill(Number(readFileSync(path.join(scratch, "report.pid"), "utf8")));
});

// @mara verifies ADR-NODE-API
test("lets Ripple finish its report after an abort", async () => {
  const failed = samples.find(
    ({ report }) => report.report === "collect" && report.outcome === "error",
  )!;
  write(scratch, { report: JSON.stringify(failed.report) });
  const env = {
    ...process.env,
    REPORT: path.join(scratch, "report"),
    READY: path.join(scratch, "ready"),
  };
  // It ends by itself, so a lost abort fails this test and does not block it.
  const wait = 'echo ready > "$READY"; for i in $(seq 200); do sleep 0.05; done';
  const polite = script(`trap 'cat "$REPORT"; exit 1' TERM; ${wait}`);
  for (const [ripple, expected] of [
    [polite, "report"],
    [script(wait), "process-error"],
  ] as const) {
    remove(env.READY);
    const controller = new AbortController();
    // Another user of the signal must not keep the abort from Ripple.
    controller.signal.addEventListener("abort", (event) => event.stopImmediatePropagation());
    const collecting = ripple.collect({ env, mode: "full", signal: controller.signal });
    await appears(env.READY);
    controller.abort();
    const result = await collecting;
    assert.equal(result.kind, expected);
    if (result.kind === "process-error") assert.equal(result.error.code, "cancelled");
  }

  remove(env.READY);
  const late = await script(wait).collect({ env, mode: "full", signal: AbortSignal.abort() });
  assert.equal(code(late), "cancelled");
  assert(!existsSync(env.READY), "Ripple started after the abort");
});

// @mara verifies ADR-NODE-API
test("has types that a caller can narrow without the types of Node", () => {
  write(installed.directory, {
    "caller.ts": `\
import { capabilitiesSync, type ProcessError, run, select, selectSync, statusSync } from "@convesoft/ripple";

export function names(): string[] {
  const result = selectSync({ nextestArgs: ["--release"] });
  if (result.kind === "process-error") return [result.error.code];
  const { report } = result;
  switch (report.outcome) {
    case "success":
      return report.tests.map(({ test }) => test);
    case "no-safe-selection":
      return report.cause === "incompatible-baseline"
        ? report.reasons.map(({ explanation }) => explanation)
        : [report.failure.recovery];
    case "error":
    case "invalid-request":
      return [report.failure.reason];
    default:
      return report satisfies never;
  }
}

export function problem(): number | string | undefined {
  const result = statusSync();
  if (result.kind !== "report" || result.report.outcome !== "error") return undefined;
  const { report } = result;
  if (report.state === undefined) return report.failure.reason;
  return report.problem === "other-format" ? report.format : report.problem;
}

export function version(): number {
  const result = capabilitiesSync();
  if (result.kind !== "report" || result.report.outcome !== "success") return 0;
  const { reports } = result.report.formats;
  // @ts-expect-error An older or newer Ripple can lack the report.
  const version: number = reports.select;
  return reports.select ?? version;
}

export async function selected(signal: AbortSignal): Promise<ReturnType<typeof selectSync>> {
  return select({ signal, output: (chunk) => chunk.length });
}

export async function failed(signal: AbortSignal): Promise<number | ProcessError> {
  const result = await run({ signal });
  if (result.kind === "process-error") return result.error;
  return result.report.outcome === "tests-failed" ? result.report.failed.length : 0;
}
`,
  });
  const tsc = path.join(
    path.dirname(createRequire(import.meta.url).resolve("typescript/package.json")),
    "bin/tsc",
  );
  const flags = [
    "--noEmit",
    "--strict",
    "--module",
    "nodenext",
    "--lib",
    "es2023,dom",
    "--types",
    "",
  ];
  execFileSync(process.execPath, [tsc, ...flags, "caller.ts"], {
    cwd: installed.directory,
    stdio: "pipe",
  });
});
