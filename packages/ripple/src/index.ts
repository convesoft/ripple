/**
 * Runs the packaged `cargo-ripple` and returns its reports. `ADR-NODE-API` in
 * `docs/interface.mara.md` of the repository describes the contract.
 */

import { execute, inspect } from "./process.js";
import type {
  CapabilitiesReport,
  CollectReport,
  RunReport,
  SelectReport,
  StatusReport,
} from "./reports.js";
import type { Result } from "./result.js";

export type {
  CapabilitiesReport,
  Change,
  CollectReport,
  Commit,
  ContextReason,
  Failure,
  Program,
  RunReport,
  SelectedTest,
  SelectReport,
  StatusReport,
  TestName,
  TestReason,
  UsageReport,
} from "./reports.js";
export type { ProcessError, Result } from "./result.js";

export interface InspectOptions {
  /** The directory to start in. The default is that of this process. */
  readonly cwd?: string;
  /** The complete environment. The default is that of this process. */
  readonly env?: Readonly<Record<string, string | undefined>>;
  /** The baseline file. The default is `target/ripple/baseline.sqlite` in the workspace. */
  readonly baseline?: string;
  /** The options for nextest that choose the suite, such as its features and profile. */
  readonly nextestArgs?: readonly string[];
  /** Where the output of the tools goes. `inherit`, the default, is standard error of this process. */
  readonly output?: "inherit" | "ignore";
}

export interface RunOptions extends Omit<InspectOptions, "output"> {
  /** As for an inspection, or a function that receives each chunk of the output. */
  readonly output?: "inherit" | "ignore" | ((chunk: Uint8Array) => void);
  /** Asks Ripple to stop the tools. The promise settles once Ripple has ended. */
  readonly signal?: AbortSignal;
}

export interface CollectOptions extends RunOptions {
  /** `full` replaces the baseline. `diff` refreshes the tests that the changes affect. */
  readonly mode: "full" | "diff";
  /**
   * Where the instrumented programs go, such as `<buildDir>/debug/<program>`. The directory belongs
   * to this checkout alone, and lies outside the checkout or below its target directory. The default
   * is a directory whose name can change.
   */
  readonly buildDir?: string;
}

// @mara implements ADR-NODE-API
// @mara implements REQ-NODE-API
/** Identify the packaged build and the features and formats it supports. */
export function capabilitiesSync(): Result<CapabilitiesReport> {
  return inspect("capabilities", [], {});
}

/** Inspect the baseline and whether it fits, without building or running tests. */
export function statusSync(options: InspectOptions = {}): Result<StatusReport> {
  return inspect("status", suite(options), options);
}

/** List the affected tests without running them. This can build the tests. */
export function selectSync(options: InspectOptions = {}): Result<SelectReport> {
  return inspect("select", suite(options), options);
}

/** List the affected tests as `selectSync` does, without blocking this process. */
export function select(options: RunOptions = {}): Promise<Result<SelectReport>> {
  return execute("select", suite(options), options);
}

/** Run the affected tests, or the full suite without a safe selection. */
export function run(options: RunOptions = {}): Promise<Result<RunReport>> {
  return execute("run", suite(options), options);
}

/** Run tests with coverage and store what each one ran as the baseline. */
export function collect(options: CollectOptions): Promise<Result<CollectReport>> {
  const { mode, buildDir } = options;
  const directory = buildDir === undefined ? [] : [`--build-dir=${buildDir}`];
  return execute("collect", [`--${mode}`, ...directory, ...suite(options)], options);
}

function suite({ baseline, nextestArgs = [] }: InspectOptions | RunOptions): string[] {
  // One argument, so a path that starts with a hyphen stays a path.
  const file = baseline === undefined ? [] : [`--baseline=${baseline}`];
  return [...file, "--", ...nextestArgs];
}
