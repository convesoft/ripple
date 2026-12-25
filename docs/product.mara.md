<a id="01MAN0664NQS8MCDD26R0PZBJ7"></a>

## Shorten the wait after a Rust edit

| Type | Goal |
| --- | --- |
| ID | GOAL-FOCUSED-TESTS |
| Status | Accepted |

Developers run the tests that exercise the code they changed. An edit to one CLI command should spare tests of unrelated commands, even when both sets of tests start the same executable.

In [Mara's measurements](background.mara.md), coverage of child processes narrowed two selections to 55 and 67 tests. The earlier policy ran 691 to 701 tests. A change to a widely used function still selected about 570.

---

<a id="01MAN06650NNJJYQSNCCFY5PRB"></a>

## Make it safe to run fewer tests

| Type | Goal |
| --- | --- |
| ID | GOAL-TRUST |
| Status | Accepted |

Developers and CI can tell why a test ran and when Ripple had too little evidence to narrow the suite. When the evidence is incomplete, favor running extra tests. Preserve the last usable coverage if a refresh fails.

---

<a id="01MAN066597S07J0H47SE1TGH7"></a>

## Give build tools the same answers as the CLI

| Type | Goal |
| --- | --- |
| ID | GOAL-INTEGRATION |
| Status | Accepted |

A developer using `cargo ripple` and a tool such as nx-rust can ask which tests a change affects. Callers can act on the answer without reading Ripple's database or matching diagnostic text.

---

<a id="01MAN09V2BXJ141SQYE8SS3AF8"></a>

## Prioritize the work needed to replace cargo-affected

| Type | Decision |
| --- | --- |
| ID | ADR-CANDIDATES |
| Status | Accepted |
| Contributes to | [GOAL-FOCUSED-TESTS](#01MAN0664NQS8MCDD26R0PZBJ7) |
| Contributes to | [GOAL-TRUST](#01MAN06650NNJJYQSNCCFY5PRB) |
| Contributes to | [GOAL-INTEGRATION](#01MAN066597S07J0H47SE1TGH7) |

Numbers 1 to 13 match the [original proposals and evidence from Mara](background.mara.md). Number 14 came later from Mara's host tests, which gain little from it. The first release covers the cases that Mara and nx-rust need to switch tools.

| Proposal | When | Reason |
| --- | --- | --- |
| 1. Limit instrumentation | First release | Keep local code visible, including code compiled through a path dependency, while avoiding work on unrelated dependencies. |
| 2. Read restricted profiles | First release | A child can write a valid profile under `umask 0777` that the merger cannot open. |
| 3. Exclude generated build output | First release | Profiles can contain thousands of ranges in generated files that a developer never edits. |
| 4. Identify builds | First release | Two builds with the same version can interpret coverage differently. |
| 5. Recover coverage from killed children | Investigate later | Check continuous LLVM profiles on both architectures before retiring rules for interrupted children. |
| 6. Salvage partial coverage | First release | A truncated child profile can hide usable evidence from other processes. |
| 7. Support nested workspaces | First release | Mixing workspace and repository paths can hide a changed file. |
| 8. Distinguish outcomes | First release | Refresh scripts need to distinguish a refusal from failed tests and tool errors. |
| 9. Inspect without writing | First release | A temporary SQLite journal can prevent Nx from using the baseline. |
| 10. Report capabilities | First release | Callers need to discover features without inferring them from database rows. |
| 11. Trace file access | Investigate later | A trace of an addon load cannot identify the sources used to build it. |
| 12. Hash Rust items | First release | Hashes allow selection without Git history and tolerate harmless line shifts. |
| 13. Select by file | First follow-up | Existing coverage can identify consumers of a source file or shared test helper. New files need a safe fallback. |
| 14. Cover libraries loaded by other hosts | Investigate later | A test can load a workspace library through a host such as Node. Check that the library's hits reach that test before scheduling the feature. |

For the follow-up, `select --files` and `run --files` would take file paths in place of change discovery. Both would select tests that execute any named file, including tests declared elsewhere.
