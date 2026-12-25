<a id="01MAN08Z8QBR5J66FNM7B5SWJA"></a>

## Let callers select tests without running them

| Type | Decision |
| --- | --- |
| ID | ADR-SEPARATE-SELECTION |
| Status | Accepted |
| Contributes to | [GOAL-INTEGRATION](product.mara.md#01MAN066597S07J0H47SE1TGH7) |
| Justifies | [REQ-RUN-PLAN](selection.mara.md#01MAN06ZCKEKQ5B22QH9RX7SWJ) |
| Justifies | [REQ-STATUS](#01MAN08ZA9WTAZCJ7N4VYMH8EY) |
| Justifies | [REQ-SELECTION-REPORT](#01MAN08ZAK65TW097YNKWT505E) |

A developer can ask Ripple to run the selection. nx-rust needs the same selection before it groups tests and produces a JUnit report for each crate. Keep both paths on the same selection rules.

| Command | Result |
| --- | --- |
| `cargo ripple capabilities` | Identify this build and the features and formats it supports. |
| `cargo ripple collect --full` | Collect the requested suite into a fresh baseline. |
| `cargo ripple collect --diff` | Refresh the existing baseline or explain why it needs a full collection. |
| `cargo ripple status` | Inspect the baseline and its compatibility without running tests. |
| `cargo ripple select` | List the affected tests and explain the selection without running them. |
| `cargo ripple run` | Run the selection with nextest or explain why the full suite runs. |

A run-only interface would make the plugin give up control of scheduling and reporting. Nx chooses projects, declares inputs, computes cache keys, and honors opt-outs. It can widen the selection for declared inputs and dependent projects. It runs Cargo doctests separately.

---

<a id="01MAN08Z91Y1A71A8BTV44AY25"></a>

## Version every public and persisted format

| Type | Requirement |
| --- | --- |
| ID | REQ-FORMAT-VERSIONS |
| Status | Draft |
| Contributes to | [GOAL-INTEGRATION](product.mara.md#01MAN066597S07J0H47SE1TGH7) |

Give each format its own version, starting at 1. This includes configuration, the database, JSON reports, and the exit status contract. Report incompatible versions before using the data. A change to the executable's release number alone cannot describe format compatibility.

---

<a id="01MAN08Z9AX0DGZ4P0G3DTJ22Q"></a>

## Identify the running build and its capabilities

| Type | Requirement |
| --- | --- |
| ID | REQ-CAPABILITIES |
| Status | Draft |
| Contributes to | [GOAL-INTEGRATION](product.mara.md#01MAN066597S07J0H47SE1TGH7) |

Report the release version, a build identifier that distinguishes different builds of that release, supported format versions, and supported features. A caller can discover support for child coverage without a baseline, even when a version manager launches Ripple.

---

<a id="01MAN08Z9MFEXTD88Y0J3CV9H4"></a>

## Return one machine-readable result

| Type | Requirement |
| --- | --- |
| ID | REQ-JSON |
| Status | Draft |
| Contributes to | [GOAL-INTEGRATION](product.mara.md#01MAN066597S07J0H47SE1TGH7) |

Every command accepts `--json`. In this mode, write one versioned result to standard output. Send progress, diagnostics for people, and test output to standard error. Identify each outcome with a stable code. For a failure or refusal, include the reason, the recovery action, and whether the previous baseline remains intact.

---

<a id="01MAN08Z9Y08PNDQJEXHP2CQ0H"></a>

## Report the outcome through the exit status

| Type | Requirement |
| --- | --- |
| ID | REQ-EXIT-STATUS |
| Status | Draft |
| Contributes to | [GOAL-INTEGRATION](product.mara.md#01MAN066597S07J0H47SE1TGH7) |

Version 1 assigns these exit statuses.

| Status | Meaning |
| --- | --- |
| `0` | Success. A refresh can leave coverage unchanged. A valid selection can include all tests or none. |
| `1` | A tool, configuration, or storage error prevented completion. |
| `2` | Collection refused to write. Any existing baseline remains intact. |
| `3` | Tests failed during a run or collection. |
| `4` | `select` could not establish a safe selection. Run the full eligible suite. |

When `run` falls back to the full suite, report the outcome of that run. A failed test remains a failure even if its coverage is unreadable.

---

<a id="01MAN08ZA9WTAZCJ7N4VYMH8EY"></a>

## Report the evidence in a baseline

| Type | Requirement |
| --- | --- |
| ID | REQ-STATUS |
| Status | Draft |
| Contributes to | [GOAL-INTEGRATION](product.mara.md#01MAN066597S07J0H47SE1TGH7) |

Inspect the baseline without building or listing tests. Report availability, identity, age, format, path base, collection context, and reasons for incompatibility. Name the tests with known gaps and the executables the baseline observed. The collector's ability to follow an executable does not prove that a test ran it.

Identify the inputs at the last successful refresh. In Git, report that revision separately from the retained collection commits. Give each commit's relation to the current revision and its distance when known.

---

<a id="01MAN08ZAK65TW097YNKWT505E"></a>

## Explain the exact selection to other programs

| Type | Requirement |
| --- | --- |
| ID | REQ-SELECTION-REPORT |
| Status | Draft |
| Contributes to | [GOAL-INTEGRATION](product.mara.md#01MAN066597S07J0H47SE1TGH7) |

Report the baseline identity and changed paths. For each path, report the relevant coverage and observed executables. Distinguish a harmless edit from a change that requires a wider selection. Explain when the caller must widen the selection.

For each selected test, give the package, binary ID, test name, and reasons for selection. Distinguish an empty set from a request for the full eligible suite. A caller can widen the selection without querying SQLite.

---

<a id="01MAN08ZBC36FEG1DY4H1XT8W5"></a>

## Expose the same operations through npm

| Type | Requirement |
| --- | --- |
| ID | REQ-NODE-API |
| Status | Draft |
| Contributes to | [GOAL-INTEGRATION](product.mara.md#01MAN066597S07J0H47SE1TGH7) |

The npm package resolves its own native executable and provides typed operations for capabilities, collection, inspection, selection, and execution. Expose synchronous inspection for Nx task hashing. Return the same outcomes and reasons as the CLI without requiring a separate installation of `cargo-ripple`.

---

<a id="01MAN08ZBME95VBTAQZP871PSZ"></a>

## Support both Linux architectures used by Mara

| Type | Requirement |
| --- | --- |
| ID | REQ-PLATFORMS |
| Status | Draft |
| Contributes to | [GOAL-INTEGRATION](product.mara.md#01MAN066597S07J0H47SE1TGH7) |

The first release provides `cargo ripple` and the npm package on Linux x86-64 and ARM64. Each supports full and incremental collection, local selection, and reuse of a compatible CI baseline on the same architecture.
