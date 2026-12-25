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
const { optionalDependencies } = readManifest(require.resolve("../package.json"));

// @mara implements ADR-NODE-API
// @mara implements ADR-NODE-DISTRIBUTION
// @mara implements REQ-PLATFORMS
export function findExecutable(): { path: string } | { error: ProcessError } {
  const platform = `${process.platform}-${process.arch}`;
  const name = PACKAGES[platform];
  if (name === undefined) {
    const supported = Object.keys(PACKAGES).join(" and ");
    const message = `Ripple does not support ${platform}. It supports ${supported}.`;
    return { error: { code: "unsupported-platform", message } };
  }
  const found = findPackage(name);
  if (found === undefined) {
    const message =
      `${name} is not installed. Install the optional dependencies of @convesoft/ripple ` +
      "on this machine. The package needs glibc.";
    return { error: { code: "missing-executable", message } };
  }
  // Node also looks in the directories above, where another release can be installed.
  const expected = isRecord(optionalDependencies) ? optionalDependencies[name] : undefined;
  if (expected === undefined || found.version !== expected) {
    const version = String(found.version);
    const message =
      `${found.directory} has version ${version}, but this @convesoft/ripple declares ${expected}. ` +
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

function readManifest(file: string): Readonly<Record<string, unknown>> {
  const manifest: unknown = JSON.parse(readFileSync(file, "utf8"));
  return isRecord(manifest) ? manifest : {};
}
