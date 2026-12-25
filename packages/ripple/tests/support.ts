/** Disposable projects: a Node project with the packed packages, and a Rust workspace. */

import { execFileSync, spawnSync } from "node:child_process";
import {
  chmodSync,
  cpSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import path from "node:path";

export type Ripple = typeof import("../src/index.ts");
export type Environment = Record<string, string | undefined>;

const root = path.resolve(import.meta.dirname, "../../..");
const pack = path.join(root, "packages/ripple/scripts/pack.mjs");
const native = `ripple-linux-${process.arch}-gnu`;

export function scratchDirectory(): string {
  return mkdtempSync(path.join(realpathSync(tmpdir()), "ripple-node-"));
}

export function remove(directory: string): void {
  rmSync(directory, { recursive: true, force: true });
}

export function write(directory: string, files: Readonly<Record<string, string>>): void {
  for (const [name, content] of Object.entries(files)) {
    const file = path.join(directory, name);
    mkdirSync(path.dirname(file), { recursive: true });
    writeFileSync(file, content);
  }
}

/** A Node project that uses the package. */
export class Consumer {
  readonly directory: string;

  constructor(directory: string) {
    this.directory = directory;
  }

  get executable(): string {
    return path.join(this.directory, "node_modules/@convesoft", native, "bin/cargo-ripple");
  }

  load(): Ripple {
    return createRequire(path.join(this.directory, "index.js"))("@convesoft/ripple");
  }

  /** A copy of this project in which a shell script stands for the executable. */
  withScript(directory: string, script: string): Consumer {
    const api = "node_modules/@convesoft/ripple";
    cpSync(path.join(this.directory, api), path.join(directory, api), { recursive: true });
    const copy = new Consumer(directory);
    write(path.dirname(copy.executable), { "cargo-ripple": `#!/bin/sh\n${script}\n` });
    chmodSync(copy.executable, 0o755);
    return copy;
  }
}

/** Packs the API, and the executable unless `only` is `api`, and installs them without a registry. */
export function installPacked(scratch: string, only?: "api"): Consumer {
  const packed = (...args: string[]) => {
    const [name, ...rest] = args;
    const command = [pack, name!, path.join(scratch, "packed"), ...rest];
    return execFileSync(process.execPath, command, { encoding: "utf8" }).trim();
  };
  const tarballs = [packed("ripple")];
  if (only !== "api") {
    // Debug information makes the package ten times as large.
    const binary = path.join(scratch, "cargo-ripple");
    execFileSync("strip", ["-o", binary, path.join(root, "target/debug/cargo-ripple")]);
    tarballs.push(packed(native, binary));
  }
  const directory = path.join(scratch, "consumer");
  write(directory, { "package.json": '{ "private": true }' });
  const flags = [
    "--offline",
    "--ignore-scripts",
    "--no-audit",
    "--no-fund",
    "--no-update-notifier",
  ];
  execFileSync("npm", ["install", ...flags, ...tarballs], {
    cwd: directory,
    env: {
      ...process.env,
      npm_config_cache: path.join(scratch, "npm-cache"),
      npm_config_userconfig: path.join(scratch, "npmrc"),
    },
    stdio: ["ignore", "ignore", "inherit"],
  });
  return new Consumer(directory);
}

const LIBRARY = `\
pub fn read() -> u8 { 1 }
pub fn write() -> u8 { 2 }
`;

/** With \`BLOCK\`, a test waits long enough for the caller to cancel it. */
const TESTS = `\
fn start() {
    println!("output of a test");
    if let Some(file) = std::env::var_os("BLOCK") {
        std::fs::write(file, std::process::id().to_string()).unwrap();
        std::thread::sleep(std::time::Duration::from_secs(60));
    }
}
#[test] fn reads() { start(); assert_eq!(app::read(), 1); }
#[test] fn writes() { start(); assert!(app::write() > 0); }
`;

/** A Rust workspace in Git, with the environment for every tool that runs there. */
export class Workspace {
  readonly directory: string;
  readonly env: Environment;

  constructor(scratch: string) {
    this.directory = path.join(scratch, "workspace");
    const outer = /^(CARGO|NEXTEST|RUSTC|RUSTFLAGS|LLVM_|GIT_|NX_|npm_)/;
    this.env = {
      ...Object.fromEntries(Object.entries(process.env).filter(([name]) => !outer.test(name))),
      CARGO_HOME: path.join(scratch, "cargo-home"),
      TMPDIR: path.join(scratch, "tmp"),
      GIT_CONFIG_GLOBAL: "/dev/null",
      GIT_CONFIG_SYSTEM: "/dev/null",
    };
    mkdirSync(this.env.TMPDIR!);
    write(this.directory, {
      "Cargo.toml": '[workspace]\nmembers = ["app"]\nresolver = "3"\n',
      "app/Cargo.toml":
        '[package]\nname = "app"\nversion = "0.1.0"\nedition = "2024"\n\n[lib]\ntest = false\ndoctest = false\n',
      "app/src/lib.rs": LIBRARY,
      "app/tests/api.rs": TESTS,
      // The default toolchain of the machine can lack the LLVM tools.
      "rust-toolchain.toml": readFileSync(path.join(root, "rust-toolchain.toml"), "utf8"),
      "shared.txt": "1",
      ".gitignore": "target/\n",
    });
    this.#tool("cargo", "generate-lockfile", "--offline");
    this.#tool("git", "init", "-q");
    this.commit();
  }

  /** Replaces the library. Without a text, it has its first content again. */
  edit(before = "", after = ""): void {
    writeFileSync(path.join(this.directory, "app/src/lib.rs"), LIBRARY.replace(before, after));
  }

  commit(): void {
    this.#tool("git", "add", ".");
    const user = ["-c", "user.name=Test", "-c", "user.email=test@example.com"];
    this.#tool("git", ...user, "commit", "-q", "-m", "change");
  }

  temporaryFiles(): string[] {
    return readdirSync(this.env.TMPDIR!);
  }

  /** What the CLI prints, and its exit status. */
  cli(executable: string, ...args: string[]): { report: unknown; status: number | null } {
    const { stdout, status } = spawnSync(executable, ["ripple", ...args], {
      cwd: this.directory,
      env: this.env,
      encoding: "utf8",
      maxBuffer: Number.POSITIVE_INFINITY,
    });
    return { report: JSON.parse(stdout), status };
  }

  #tool(command: string, ...args: string[]): void {
    execFileSync(command, args, { cwd: this.directory, env: this.env, stdio: "pipe" });
  }
}

/** Waits for a file and returns its content. */
export async function appears(file: string): Promise<string> {
  const end = Date.now() + 60_000;
  while (Date.now() < end) {
    const text = existsSync(file) ? readFileSync(file, "utf8") : "";
    if (text !== "") return text;
    await new Promise((resolve) => setTimeout(resolve, 20));
  }
  throw new Error(`${file} did not appear`);
}
