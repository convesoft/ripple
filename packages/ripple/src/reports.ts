/**
 * The reports of `cargo ripple <command> --json`, with the field names of the CLI. The types derive
 * from the shapes that check the reports. `docs/interface.mara.md` in the repository describes the
 * fields.
 */

import {
  absent,
  allOf,
  code,
  fields,
  type Infer,
  integer,
  list,
  none,
  nonEmpty,
  nullable,
  object,
  oneOf,
  record,
  type Shape,
  string,
} from "./shape.js";

// @mara implements ADR-NODE-API
/** The version of each report that the shapes below describe. */
export const versions = {
  capabilities: 1,
  collect: 1,
  run: 1,
  select: 1,
  status: 1,
  usage: 1,
} as const;

const failure = object(
  fields({
    reason: string,
    /** What the caller can do next. */
    recovery: string,
    /** The state of the baseline that existed before the command. */
    previous_baseline: code("intact", "absent", "unverified"),
  }),
);
export type Failure = Infer<typeof failure>;

const success = fields({ outcome: code("success"), failure: absent });
const error = fields({ outcome: code("error"), failure });
const refused = fields({ outcome: code("refused"), failure });
const testsFailed = fields({ outcome: code("tests-failed"), failure });
const noSafeSelection = fields({ outcome: code("no-safe-selection"), failure });

const testFields = fields({ package: string, binary: string, test: string });
const testName = object(testFields);
export type TestName = Infer<typeof testName>;

const gaps = list(
  code("no-profile", "unusable-profile", "lost-hits", "unresolved-source", "outside-root"),
);

const program = object(
  fields({ kind: code("test", "executable", "example"), package: string, name: string }),
);
export type Program = Infer<typeof program>;

/** An input that differs. `null` means that the side lacks the input. */
const contextReason = object(
  fields({
    /** `path-base` or the name of an input. */
    input: string,
    baseline: nullable(string),
    current: nullable(string),
    explanation: string,
  }),
);
export type ContextReason = Infer<typeof contextReason>;

const commit = object(
  fields({
    revision: string,
    /** What the commit is to the current revision. */
    relation: code("same", "ancestor", "descendant", "diverged", "unknown"),
    /** The number of commits in between, if it is known. */
    distance: nullable(integer),
  }),
);
export type Commit = Infer<typeof commit>;

/** What `status` and `collect` report about a baseline. */
const evidence = fields({
  identity: string,
  /** The version of the database format. */
  format: integer,
  /** The Cargo workspace from the reported root. Empty if they are the same. */
  path_base: string,
  /** `null` without Git or before the first commit. */
  current_revision: nullable(string),
  /** The last successful refresh, which changes are compared with. */
  refresh: object(
    fields({
      /** Seconds since the Unix epoch. */
      at: integer,
      age_seconds: integer,
      commit: nullable(commit),
    }),
  ),
  /** The collections that supplied the coverage of at least one test. */
  origins: list(commit),
  context: list(object(fields({ input: string, value: string }))),
  /** Every test without complete coverage. */
  gaps: list(object(allOf(testFields, fields({ gaps })))),
  /** Every program that at least one test ran. */
  programs: list(program),
});

/** Why a change can affect more than the tests with hits in it. */
const changeCause = code(
  "unparsed",
  "outside-functions",
  "added-function",
  "resolution",
  "compile-time",
  "attribute-macro",
  "local-declaration",
  "position",
  "unexplained",
);

const change = object(
  fields({
    /** From the reported root. */
    path: string,
    change: code("added", "removed", "modified"),
    effect: code("harmless", "tests", "packages", "unbounded"),
    /** Why the effect is wider than `tests`. */
    causes: list(changeCause),
    packages: list(string),
    /** How many stored tests have hits in the path. */
    covering_tests: integer,
    /** The programs that those tests ran. */
    programs: list(program),
  }),
);
export type Change = Infer<typeof change>;

/** A file on which the build depends and that path rules with the filterset `none()` silence. */
const silencedFile = object(
  fields({
    /** From the reported root. */
    path: string,
    /** The TOML path of each rule. */
    rules: nonEmpty(string),
  }),
);
export type SilencedFile = Infer<typeof silencedFile>;

/** What the comparison with a baseline that fits found. */
const compared = {
  changes: list(change),
  /** Rules keep what the build shows to depend on these files out of the selection. */
  silenced: list(silencedFile),
};

const testReason = object(
  oneOf(
    fields({ reason: code("changed-item"), path: string, items: list(string) }),
    fields({ reason: code("changed-file"), path: string }),
    fields({ reason: code("uncertain-change"), path: string, cause: changeCause }),
    fields({ reason: code("path-rule"), rule: string, paths: list(string) }),
    fields({ reason: code("new-test") }),
    fields({ reason: code("coverage-gap"), gaps }),
  ),
);
export type TestReason = Infer<typeof testReason>;

const selectedTest = object(allOf(testFields, fields({ reasons: list(testReason) })));
export type SelectedTest = Infer<typeof selectedTest>;

const tests = fields({
  selection: code("tests"),
  baseline: string,
  identity: string,
  ...compared,
  /** An empty list means that no eligible test is affected. */
  tests: list(selectedTest),
});

const fullSuite = oneOf(
  fields({
    selection: code("full-suite"),
    cause: code("missing-baseline", "other-format"),
    baseline: string,
  }),
  fields({
    selection: code("full-suite"),
    cause: code("incompatible-baseline"),
    baseline: string,
    identity: string,
    reasons: list(contextReason),
  }),
  fields({
    selection: code("full-suite"),
    cause: code("unbounded-change"),
    baseline: string,
    identity: string,
    ...compared,
  }),
);

/** An error that prevented a selection, with what was found out before it. */
const unselected = allOf(
  fields({ selection: absent, baseline: string }),
  oneOf(
    // No baseline was read.
    fields({ identity: absent, changes: absent, silenced: absent }),
    // The inputs were not compared.
    fields({ identity: string, changes: absent, silenced: absent }),
    fields({ identity: string, ...compared }),
  ),
);

const executed = fields({
  /** How many tests nextest reported as run. */
  executed: integer,
});
const deviations = fields({
  /** The planned tests without a result. */
  missing: list(testName),
  /** The tests that ran outside the plan. */
  unexpected: list(testName),
});
const noDeviations = fields({ missing: none, unexpected: none });

/** What ran. A failed test decides the outcome, whatever else went wrong. */
const results = oneOf(
  allOf(success, executed, fields({ failed: none }), noDeviations),
  allOf(testsFailed, executed, fields({ failed: nonEmpty(testName) }), deviations),
  allOf(error, executed, fields({ failed: none }), deviations),
);
const noResults = allOf(fields({ executed: code(0), failed: none }), noDeviations);

const stored = allOf(
  fields({
    result: code("new-coverage", "unchanged-coverage"),
    /** How many tests the baseline holds. */
    tests: integer,
    /** How many tests ran now. */
    ran: integer,
    /** How many tests kept their earlier evidence. */
    retained: integer,
    /** The stored tests that no longer exist. */
    removed: list(testName),
    /** Why coverage was lost. */
    losses: list(object(allOf(testFields, fields({ attempt: integer, reason: string })))),
  }),
  evidence,
);

const notStored = fields({
  result: code("not-stored"),
  paths: list(string),
  inputs: list(string),
  failed: list(testName),
  missing: list(testName),
  unexpected: list(testName),
  unaccounted: list(testName),
  hidden: list(testName),
});

const collection = allOf(
  fields({ baseline: string }),
  // Ripple compares the changes only with a baseline that fits.
  oneOf(
    fields({
      /** The changed paths that made a refresh run the full suite. */
      fallback_paths: list(string),
      /** Rules kept what the build shows to depend on these files out of the refresh. */
      silenced: list(silencedFile),
      reasons: none,
    }),
    fields({
      fallback_paths: none,
      silenced: none,
      /** Why the baseline does not fit, which made a refresh run the full suite. */
      reasons: nonEmpty(contextReason),
    }),
  ),
);

const capabilities = object(
  allOf(
    fields({ report: code("capabilities"), version: code(versions.capabilities) }),
    oneOf(
      allOf(
        success,
        fields({
          release: string,
          /** Two different builds of one release differ here. */
          build: string,
          operations: list(string),
          /** A missing name means that the build does not support the feature. */
          features: list(string),
          formats: object(
            fields({
              configuration: integer,
              database: integer,
              exit_status: integer,
              reports: record(integer),
            }),
          ),
        }),
      ),
      error,
    ),
  ),
);
export type CapabilitiesReport = Infer<typeof capabilities>;

const status = object(
  allOf(
    fields({ report: code("status"), version: code(versions.status) }),
    oneOf(
      allOf(success, fields({ state: code("missing"), baseline: string })),
      allOf(success, fields({ state: code("usable"), baseline: string }), evidence),
      allOf(
        success,
        fields({ state: code("incompatible"), baseline: string, reasons: list(contextReason) }),
        evidence,
      ),
      allOf(
        error,
        fields({ state: code("unreadable"), baseline: string }),
        oneOf(
          fields({ problem: code("inaccessible", "not-a-baseline", "damaged", "unsettled") }),
          /** `format` is the version that another Ripple wrote. */
          fields({ problem: code("other-format"), format: integer }),
        ),
      ),
      allOf(error, fields({ state: absent })),
    ),
  ),
);
export type StatusReport = Infer<typeof status>;

const select = object(
  allOf(
    fields({ report: code("select"), version: code(versions.select) }),
    oneOf(
      allOf(success, tests),
      allOf(noSafeSelection, fullSuite),
      // Not even the place of the baseline is known. This comes before the errors that name it.
      allOf(error, fields({ selection: absent, baseline: absent })),
      allOf(error, unselected),
    ),
  ),
);
export type SelectReport = Infer<typeof select>;

const run = object(
  allOf(
    fields({ report: code("run"), version: code(versions.run) }),
    oneOf(
      allOf(results, oneOf(tests, fullSuite)),
      allOf(error, fields({ selection: absent, baseline: absent })),
      allOf(error, unselected, noResults),
    ),
  ),
);
export type RunReport = Infer<typeof run>;

const collect = object(
  allOf(
    fields({ report: code("collect"), version: code(versions.collect) }),
    oneOf(
      allOf(success, collection, stored),
      allOf(
        refused,
        collection,
        notStored,
        fields({
          cause: code(
            "dirty-checkout",
            "conflicting-report",
            "no-tests",
            "changed-inputs",
            "missing-results",
            "no-usable-coverage",
            "replaced-baseline",
            "unreadable-baseline",
            "missing-baseline",
            "hidden-tests",
          ),
        }),
      ),
      allOf(testsFailed, collection, notStored, fields({ cause: code("tests-failed") })),
      allOf(
        error,
        collection,
        notStored,
        fields({
          cause: code(
            "invalid-workspace",
            "unreadable-checkout",
            "setup-failed",
            "unknown-inputs",
            "build-failed",
            "discovery-failed",
            "run-failed",
            "storage-failed",
            "interrupted",
          ),
        }),
      ),
      // The place of the baseline is unknown.
      allOf(error, fields({ result: absent })),
    ),
  ),
);
export type CollectReport = Infer<typeof collect>;

export const usage = object(
  fields({
    report: code("usage"),
    version: code(versions.usage),
    outcome: code("invalid-request"),
    failure,
  }),
);
/** The answer to a request that Ripple cannot parse. */
export type UsageReport = Infer<typeof usage>;

/** The report of each command. */
export interface Reports {
  capabilities: CapabilitiesReport;
  status: StatusReport;
  select: SelectReport;
  run: RunReport;
  collect: CollectReport;
}
export type Command = keyof Reports;

export const shapes: { readonly [C in Command]: Shape<Reports[C]> } = {
  capabilities,
  status,
  select,
  run,
  collect,
};

/** Version 1 of the exit status contract. */
export const exitStatuses: Record<(Reports[Command] | UsageReport)["outcome"], number> = {
  success: 0,
  "invalid-request": 1,
  error: 1,
  refused: 2,
  "tests-failed": 3,
  "no-safe-selection": 4,
};
