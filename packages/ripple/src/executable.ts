/** Finds the executable in the package for this platform. */

import { createRequire } from "node:module";

import type { ProcessError } from "./result.js";

const PACKAGES: Readonly<Record<string, string>> = {
  "linux-x64": "@convesoft/ripple-linux-x64-gnu",
  "linux-arm64": "@convesoft/ripple-linux-arm64-gnu",
};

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
  try {
    return { path: createRequire(import.meta.url).resolve(`${name}/bin/cargo-ripple`) };
  } catch {
    const message =
      `${name} is not installed. Install the optional dependencies of @convesoft/ripple ` +
      "on this machine. The package needs glibc.";
    return { error: { code: "missing-executable", message } };
  }
}
