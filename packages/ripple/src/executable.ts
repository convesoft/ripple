/** Finds the executable in the package for this platform. */

import { existsSync, readFileSync } from "node:fs";
import { createRequire } from "node:module";
import path from "node:path";

import type { ProcessError } from "./result.js";
import { isRecord } from "./shape.js";

const PACKAGES: Readonly<Record<string, string>> = {
  "linux-x64": "@convesoft/ripple-linux-x64-gnu",
  "linux-arm64": "@convesoft/ripple-linux-arm64-gnu",
};

const require = createRequire(import.meta.url);
/** Read once, with this code. An update can replace the file while the code stays loaded. */
const { version: expected } = readManifest(require.resolve("../package.json"));
/** Read once, since Node collects a whole diagnostic report for it. */
const hasGlibc = process.platform === "linux" && findGlibc() !== undefined;

// @mara implements ADR-NODE-API
// @mara implements ADR-NODE-DISTRIBUTION
// @mara implements REQ-PLATFORMS
export function findExecutable(): { path: string } | { error: ProcessError } {
  const platform = `${process.platform}-${process.arch}`;
  const name = PACKAGES[platform];
  if (name === undefined || !hasGlibc) {
    const supported = Object.keys(PACKAGES).join(" and ");
    const system = name === undefined ? platform : `${platform} without glibc, such as with musl`;
    const message = `Ripple does not support ${system}. It supports ${supported} with glibc.`;
    return { error: { code: "unsupported-platform", message } };
  }
  const found = findPackage(name);
  if (found === undefined) {
    const message =
      `${name} is not installed. Install the optional dependencies of @convesoft/ripple ` +
      "on this machine.";
    return { error: { code: "missing-executable", message } };
  }
  // Node also looks in the directories above, where another release can be installed.
  if (found.version !== expected) {
    const version = String(found.version);
    const message =
      `${found.directory} has version ${version}, but this @convesoft/ripple has ${expected}. ` +
      "Install the optional dependencies of @convesoft/ripple on this machine.";
    return { error: { code: "mismatched-executable", message, version, expected: String(expected) } };
  }
  return { path: found.executable };
}

function findPackage(name: string) {
  try {
    const manifest = require.resolve(`${name}/package.json`);
    const directory = path.dirname(manifest);
    const executable = path.join(directory, "bin/cargo-ripple");
    if (!existsSync(executable)) return undefined;
    return { directory, executable, version: readManifest(manifest).version };
  } catch {
    return undefined;
  }
}

/** The version of glibc that this process runs with. `undefined` with another C library. */
function findGlibc(): unknown {
  const settings: NodeJS.ProcessReport & { excludeNetwork?: boolean } = process.report;
  const { excludeNetwork } = settings;
  // Otherwise Node looks up the name of every host that this process has a connection to.
  settings.excludeNetwork = true;
  try {
    const report: unknown = settings.getReport();
    const header = isRecord(report) ? report.header : undefined;
    return isRecord(header) ? header.glibcVersionRuntime : undefined;
  } finally {
    settings.excludeNetwork = excludeNetwork;
  }
}

function readManifest(file: string): Readonly<Record<string, unknown>> {
  const manifest: unknown = JSON.parse(readFileSync(file, "utf8"));
  return isRecord(manifest) ? manifest : {};
}
