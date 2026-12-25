/** What a call returns, and how the end of the process becomes a result. */

import {
  type Command,
  exitStatuses,
  type Reports,
  shapes,
  type UsageReport,
  usage,
  versions,
} from "./reports.js";
import { isRecord, Mismatch, parse } from "./shape.js";

/** Why there is no report to trust. */
export type ProcessError = { readonly message: string } & (
  | {
      readonly code:
        | "unsupported-platform"
        | "missing-executable"
        | "not-started"
        /** The caller cancelled the call before Ripple could report. */
        | "cancelled"
        | "malformed-report";
    }
  | {
      readonly code: "mismatched-executable";
      /** The version of the package that was found. */
      readonly version: string;
      readonly expected: string;
    }
  | { readonly code: "terminated"; readonly signal: string }
  | { readonly code: "no-report" | "status-mismatch"; readonly exitStatus: number }
  | {
      readonly code: "unsupported-version";
      readonly report: string;
      readonly version: number;
      readonly supported: number;
    }
);

/**
 * Either what Ripple answered, which includes refusals, failed tests, and a missing safe selection,
 * or why there is no answer.
 */
export type Result<R> =
  | { readonly kind: "report"; readonly report: R | UsageReport }
  | { readonly kind: "process-error"; readonly error: ProcessError };

/** How the process ended. */
export interface End {
  readonly stdout: Uint8Array;
  /** `null` after a signal. */
  readonly status: number | null;
  readonly signal: string | null;
}

export function failed(error: ProcessError): Result<never> {
  return { kind: "process-error", error };
}

// @mara implements ADR-NODE-API
// @mara implements REQ-FORMAT-VERSIONS
/** The name and the version come first, since they decide what the other fields mean. */
export function judge<C extends Command>(command: C, end: End): Result<Reports[C]> {
  if (end.status === null) {
    const signal = end.signal ?? "a signal";
    return failed({ code: "terminated", message: `Ripple was ended by ${signal}.`, signal });
  }
  const exitStatus = end.status;
  const value = json(end.stdout);
  if (!isRecord(value) || typeof value.report !== "string" || typeof value.version !== "number") {
    const message = `Ripple exited with status ${exitStatus} and printed no report.`;
    return failed({ code: "no-report", message, exitStatus });
  }
  const { report: name, version } = value;
  if (name !== command && name !== "usage") {
    const message = `Ripple printed the report ${name} for the command ${command}.`;
    return failed({ code: "malformed-report", message });
  }
  const supported = versions[name === "usage" ? name : command];
  if (version !== supported) {
    const message =
      `Ripple printed version ${version} of the report ${name}, but this package reads version ` +
      `${supported}. Install matching versions of the Ripple packages.`;
    return failed({ code: "unsupported-version", message, report: name, version, supported });
  }
  let report: Reports[C] | UsageReport;
  try {
    report = name === "usage" ? parse(usage, value) : parse(shapes[command], value);
  } catch (error) {
    if (!(error instanceof Mismatch)) throw error;
    const message = `Ripple printed a ${name} report that does not fit its version: ${error.message}.`;
    return failed({ code: "malformed-report", message });
  }
  // The exit status decides if the two disagree.
  if (exitStatuses[report.outcome] !== exitStatus) {
    const message = `Ripple reported ${report.outcome} but exited with status ${exitStatus}.`;
    return failed({ code: "status-mismatch", message, exitStatus });
  }
  return { kind: "report", report };
}

/** Without `fatal`, an invalid byte would become a character of a report that looks valid. */
const utf8 = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });

function json(bytes: Uint8Array): unknown {
  try {
    return JSON.parse(utf8.decode(bytes));
  } catch {
    return undefined;
  }
}
