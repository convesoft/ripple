#!/usr/bin/env node
// Packs one npm package into a tarball and prints its path. It publishes nothing.
//
//   pack.mjs ripple <out-dir>                          the Node API, after `nx build ripple`
//   pack.mjs ripple-linux-x64-gnu <out-dir> <binary>   the executable for one platform
//
// Every package gets the version of the Cargo workspace.

import { execFileSync } from "node:child_process";
import {
  chmodSync,
  closeSync,
  copyFileSync,
  cpSync,
  lstatSync,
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
/** `machine` is the architecture in the header of an ELF file. */
const PLATFORMS = {
  "ripple-linux-arm64-gnu": { cpu: "arm64", machine: 183 },
  "ripple-linux-x64-gnu": { cpu: "x64", machine: 62 },
};
const EXECUTABLE = "bin/cargo-ripple";

const [name, outDir, binary, ...rest] = process.argv.slice(2);
const platform = Object.hasOwn(PLATFORMS, name ?? "") ? PLATFORMS[name] : undefined;
if (
  !outDir ||
  rest.length > 0 ||
  (name !== "ripple" && !platform) ||
  Boolean(platform) !== Boolean(binary)
) {
  const names = Object.keys(PLATFORMS).join("|");
  console.error(
    `usage: pack.mjs ripple <out-dir>\n       pack.mjs <${names}> <out-dir> <binary>`,
  );
  process.exit(2);
}

const scratch = mkdtempSync(path.join(os.tmpdir(), "ripple-pack-"));
try {
  const stage = path.join(scratch, "package");
  mkdirSync(stage);
  const api = JSON.parse(readFileSync(path.join(root, "packages/ripple/package.json"), "utf8"));
  const version = cargoVersion();
  // The API compares its version with that of the platform package, even in the source workspace.
  if (api.version !== version) {
    throw new Error(`packages/ripple/package.json has version ${api.version}, but Cargo ${version}`);
  }
  const manifest = platform ? platformManifest(api) : apiManifest(api);
  if (platform) {
    requireExecutable(binary, platform);
    mkdirSync(path.join(stage, "bin"));
    copyFileSync(binary, path.join(stage, EXECUTABLE));
    chmodSync(path.join(stage, EXECUTABLE), 0o755);
  } else {
    cpSync(path.join(root, "packages/ripple/dist"), path.join(stage, "dist"), { recursive: true });
    copyFileSync(path.join(root, "packages/ripple/README.md"), path.join(stage, "README.md"));
  }
  for (const license of ["LICENSE-APACHE", "LICENSE-MIT"]) {
    copyFileSync(path.join(root, license), path.join(stage, license));
    manifest.files.push(license);
  }
  writeFileSync(path.join(stage, "package.json"), `${JSON.stringify(manifest, null, 2)}\n`);

  const flags = ["--json", "--ignore-scripts", "--offline", "--no-update-notifier"];
  const cache = ["--cache", path.join(scratch, "npm-cache")];
  const packed = execFileSync(
    "npm",
    ["pack", stage, "--pack-destination", scratch, ...flags, ...cache],
    {
      encoding: "utf8",
      stdio: ["ignore", "pipe", "inherit"],
    },
  );
  const [{ filename, files }] = Object.values(JSON.parse(packed));
  requirePacked(files, stage);
  mkdirSync(outDir, { recursive: true });
  copyFileSync(path.join(scratch, filename), path.join(outDir, filename));
  console.log(path.resolve(outDir, filename));
} finally {
  rmSync(scratch, { recursive: true, force: true });
}

function apiManifest(api) {
  // An exact version keeps the reports and their reader together.
  const optionalDependencies = Object.fromEntries(
    Object.keys(PLATFORMS).map((platform) => [`@convesoft/${platform}`, api.version]),
  );
  return { ...api, optionalDependencies };
}

function platformManifest({ version, private: isPrivate, license, repository, homepage, engines }) {
  return {
    name: `@convesoft/${name}`,
    version,
    private: isPrivate,
    description: `The cargo-ripple executable for Linux ${platform.cpu} with glibc, run by @convesoft/ripple`,
    license,
    repository,
    homepage,
    engines,
    os: ["linux"],
    cpu: [platform.cpu],
    libc: ["glibc"],
    files: [EXECUTABLE],
  };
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
function requireExecutable(file, { cpu, machine }) {
  // npm leaves a symbolic link out of the tarball.
  if (!lstatSync(file).isFile()) throw new Error(`${file} is no regular file`);
  const header = Buffer.alloc(20);
  const descriptor = openSync(file);
  readSync(descriptor, header);
  closeSync(descriptor);
  const isElf = header.readUInt32BE(0) === 0x7f454c46;
  if (!isElf || header.readUInt16LE(18) !== machine) {
    throw new Error(`${file} is no executable for Linux ${cpu}`);
  }
}

/** `files` is what npm found in the tarball. */
function requirePacked(files, stage) {
  const required = platform ? EXECUTABLE : "dist/index.js";
  const found = files.find((file) => file.path === required);
  const { size } = lstatSync(path.join(stage, required));
  if (found?.size !== size) throw new Error(`the tarball lacks ${required} or a part of it`);
  if (platform && found.mode !== 0o755) {
    throw new Error(`${required} has the mode ${found.mode.toString(8)} in the tarball`);
  }
}
