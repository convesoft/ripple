#!/usr/bin/env node
// Packs one npm package into a tarball and prints its path. It publishes nothing.
//
//   pack.mjs ripple <out-dir>                          the Node API, after `nx build ripple`
//   pack.mjs ripple-linux-x64-gnu <out-dir> <binary>   the executable for one platform
//
// Every package gets the version of the Cargo workspace.

import { execFileSync } from "node:child_process";
import {
  closeSync,
  cpSync,
  mkdirSync,
  mkdtempSync,
  openSync,
  readFileSync,
  readSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import os from "node:os";
import path from "node:path";

const root = path.resolve(import.meta.dirname, "../../..");
const PLATFORMS = ["ripple-linux-arm64-gnu", "ripple-linux-x64-gnu"];
/** The architecture in the header of an ELF file. */
const MACHINES = { x64: 62, arm64: 183 };

const [name, outDir, binary, ...rest] = process.argv.slice(2);
const isPlatform = PLATFORMS.includes(name);
if (
  !outDir ||
  rest.length > 0 ||
  (name !== "ripple" && !isPlatform) ||
  isPlatform !== Boolean(binary)
) {
  console.error(
    `usage: pack.mjs ripple <out-dir>\n       pack.mjs <${PLATFORMS.join("|")}> <out-dir> <binary>`,
  );
  process.exit(2);
}

const manifestOf = (name) =>
  JSON.parse(readFileSync(path.join(root, "packages", name, "package.json"), "utf8"));
const manifest = { ...manifestOf(name), version: cargoVersion() };
const stage = mkdtempSync(path.join(os.tmpdir(), "ripple-pack-"));
try {
  if (isPlatform) {
    requireMachine(binary, manifest.cpu[0]);
    mkdirSync(path.join(stage, "bin"));
    cpSync(binary, path.join(stage, "bin/cargo-ripple"));
  } else {
    // An exact version keeps the reports and their reader together.
    manifest.optionalDependencies = Object.fromEntries(
      PLATFORMS.map((platform) => [manifestOf(platform).name, manifest.version]),
    );
    cpSync(path.join(root, "packages/ripple/dist"), path.join(stage, "dist"), { recursive: true });
    cpSync(path.join(root, "packages/ripple/README.md"), path.join(stage, "README.md"));
  }
  for (const license of ["LICENSE-APACHE", "LICENSE-MIT"]) {
    cpSync(path.join(root, license), path.join(stage, license));
    manifest.files.push(license);
  }
  writeFileSync(path.join(stage, "package.json"), `${JSON.stringify(manifest, null, 2)}\n`);
  mkdirSync(outDir, { recursive: true });
  const flags = ["--json", "--ignore-scripts", "--offline", "--no-update-notifier"];
  const cache = ["--cache", path.join(stage, ".npm")];
  const packed = execFileSync(
    "npm",
    ["pack", stage, "--pack-destination", outDir, ...flags, ...cache],
    {
      encoding: "utf8",
      stdio: ["ignore", "pipe", "inherit"],
    },
  );
  const [{ filename }] = Object.values(JSON.parse(packed));
  console.log(path.resolve(outDir, filename));
} finally {
  rmSync(stage, { recursive: true, force: true });
}

function cargoVersion() {
  const metadata = execFileSync("cargo", ["metadata", "--no-deps", "--format-version=1"], {
    cwd: root,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "inherit"],
  });
  return JSON.parse(metadata).packages.find((found) => found.name === "cargo-ripple").version;
}

/** Without this, a build for the wrong target would fail only on the user's machine. */
function requireMachine(file, cpu) {
  const header = Buffer.alloc(20);
  const descriptor = openSync(file);
  readSync(descriptor, header);
  closeSync(descriptor);
  const isElf = header.readUInt32BE(0) === 0x7f454c46;
  if (!isElf || header.readUInt16LE(18) !== MACHINES[cpu]) {
    throw new Error(`${file} is no executable for Linux ${cpu}`);
  }
}
