/** Starts the executable and waits for it to end. */

import { type ChildProcess, spawn, spawnSync } from "node:child_process";
import { addAbortListener, once } from "node:events";
import { buffer } from "node:stream/consumers";
import { setTimeout } from "node:timers/promises";

import { findExecutable } from "./executable.js";
import type { InspectOptions, RunOptions } from "./index.js";
import type { Command, Reports } from "./reports.js";
import { failed, judge, type ProcessError, type Result } from "./result.js";

/** How long the output may stay open after Ripple has ended. A test can leave a process behind. */
const OUTPUT_GRACE_MS = 1000;

const CANCELLED = failed({
  code: "cancelled",
  message: "The caller cancelled the call before Ripple could report.",
});

// @mara implements ADR-NODE-API
// @mara implements REQ-NODE-API
export function inspect<C extends Command>(
  command: C,
  args: readonly string[],
  { cwd, env, output = "inherit" }: InspectOptions,
): Result<Reports[C]> {
  const executable = findExecutable();
  if ("error" in executable) return failed(executable.error);
  let error: unknown;
  try {
    const ended = spawnSync(executable.path, [command, "--json", ...args], {
      cwd,
      env,
      // The default would end Ripple at a report of 1 MiB.
      maxBuffer: Number.POSITIVE_INFINITY,
      stdio: ["ignore", "pipe", output],
    });
    if (!ended.error) return judge(command, ended);
    error = ended.error;
  } catch (thrown) {
    // An argument with a null byte, for example.
    error = thrown;
  }
  return failed(notStarted(executable.path, cwd, error));
}

// @mara implements ADR-NODE-API
// @mara implements REQ-NODE-API
export async function execute<C extends Command>(
  command: C,
  args: readonly string[],
  { cwd, env, output = "inherit", signal }: RunOptions,
): Promise<Result<Reports[C]>> {
  const executable = findExecutable();
  if ("error" in executable) return failed(executable.error);
  if (signal?.aborted) return CANCELLED;
  const cancel = () => child.kill("SIGTERM");
  let child: ChildProcess;
  let listener: Disposable | undefined;
  try {
    child = spawn(executable.path, [command, "--json", ...args], {
      cwd,
      env,
      stdio: ["ignore", "pipe", typeof output === "function" ? "pipe" : output],
    });
    // Another listener of the signal can stop its event. This one still gets it.
    listener = signal && addAbortListener(signal, cancel);
    if (typeof output === "function") child.stderr?.on("data", output);
    const outputClosed = child.stderr && once(child.stderr, "close");
    const [stdout] = await Promise.all([
      child.stdout ? buffer(child.stdout) : new Uint8Array(),
      // This fails if the process did not start.
      once(child, "exit"),
    ]);
    const { exitCode: status, signalCode } = child;
    if (outputClosed) {
      await Promise.race([outputClosed, setTimeout(OUTPUT_GRACE_MS, undefined, { ref: false })]);
      child.stderr?.destroy();
    }
    if (signal?.aborted && signalCode !== null) return CANCELLED;
    return judge(command, { stdout, status, signal: signalCode });
  } catch (error) {
    return failed(notStarted(executable.path, cwd, error));
  } finally {
    listener?.[Symbol.dispose]();
  }
}

function notStarted(executable: string, cwd: string | undefined, error: unknown): ProcessError {
  const reason = error instanceof Error ? error.message : String(error);
  const message = `Cannot start ${executable} in ${cwd ?? "the current directory"}: ${reason}`;
  return { code: "not-started", message };
}
