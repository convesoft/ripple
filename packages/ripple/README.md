# @convesoft/ripple

Runs only the tests that a change affects, for Rust workspaces that use [cargo-nextest](https://nexte.st). The package brings its own `cargo-ripple` executable for Linux on x86-64 and ARM64 with glibc. It needs Node 26 or newer, Cargo, and cargo-nextest.

```js
import { collect, run, selectSync } from "@convesoft/ripple";

await collect({ mode: "full", cwd: workspace });

const selected = selectSync({ cwd: workspace });
if (selected.kind === "process-error") throw new Error(selected.error.message);
if (selected.report.outcome === "success") console.log(selected.report.tests);

const ran = await run({ cwd: workspace, signal: AbortSignal.timeout(600_000) });
```

Every function returns a result and throws for no outcome of Ripple.

- `kind: "report"` holds the object that `cargo ripple <command> --json` prints. A refusal, a failed test, and a missing safe selection are reports too. Read `report.outcome`.
- `kind: "process-error"` means that there is no report to trust. Read `error.code` and `error.message`.

`capabilitiesSync`, `statusSync`, and `selectSync` block until they have an answer. `select`, `run`, and `collect` return promises and take an `AbortSignal`. `selectSync` and `select` can build the tests. The output of the tools goes to standard error unless you set `output`.

The [interface documentation](https://github.com/convesoft/ripple/blob/main/docs/interface.mara.md) describes every option, error code, and report field.
