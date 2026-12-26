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
| Status | Accepted |
| Contributes to | [GOAL-INTEGRATION](product.mara.md#01MAN066597S07J0H47SE1TGH7) |

Give each format its own version, starting at 1. This includes configuration, the database, JSON reports, and the exit status contract. Report incompatible versions before using the data. A change to the executable's release number alone cannot describe format compatibility.

---

<a id="01MAN08Z9AX0DGZ4P0G3DTJ22Q"></a>

## Identify the running build and its capabilities

| Type | Requirement |
| --- | --- |
| ID | REQ-CAPABILITIES |
| Status | Accepted |
| Contributes to | [GOAL-INTEGRATION](product.mara.md#01MAN066597S07J0H47SE1TGH7) |

Report the release version, a build identifier that distinguishes different builds of that release, supported format versions, and supported features. A caller can discover support for child coverage without a baseline, even when a version manager launches Ripple.

---

<a id="01MAN08Z9MFEXTD88Y0J3CV9H4"></a>

## Return one machine-readable result

| Type | Requirement |
| --- | --- |
| ID | REQ-JSON |
| Status | Accepted |
| Contributes to | [GOAL-INTEGRATION](product.mara.md#01MAN066597S07J0H47SE1TGH7) |

Every command accepts `--json`. In this mode, write one versioned result to standard output. Send progress, diagnostics for people, and test output to standard error. Identify each outcome with a stable code. For a failure or refusal, include the reason, the recovery action, and whether the previous baseline remains intact.

---

<a id="01MAN08Z9Y08PNDQJEXHP2CQ0H"></a>

## Report the outcome through the exit status

| Type | Requirement |
| --- | --- |
| ID | REQ-EXIT-STATUS |
| Status | Accepted |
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
| Status | Accepted |
| Contributes to | [GOAL-INTEGRATION](product.mara.md#01MAN066597S07J0H47SE1TGH7) |

Inspect the baseline without building or listing tests. Report availability, identity, age, format, path base, collection context, and reasons for incompatibility. Name the tests with known gaps and the executables the baseline observed. The collector's ability to follow an executable does not prove that a test ran it.

Identify the inputs at the last successful refresh. In Git, report that revision separately from the retained collection commits. Give each commit's relation to the current revision and its distance when known.

---

<a id="01MAN08ZAK65TW097YNKWT505E"></a>

## Explain the exact selection to other programs

| Type | Requirement |
| --- | --- |
| ID | REQ-SELECTION-REPORT |
| Status | Accepted |
| Contributes to | [GOAL-INTEGRATION](product.mara.md#01MAN066597S07J0H47SE1TGH7) |

Report the baseline identity and changed paths. For each path, report the relevant coverage and observed executables. Distinguish a harmless edit from a change that requires a wider selection. Explain when the caller must widen the selection.

For each selected test, give the package, binary ID, test name, and reasons for selection. Distinguish an empty set from a request for the full eligible suite. A caller can widen the selection without querying SQLite.

---

<a id="01MAN08ZBC36FEG1DY4H1XT8W5"></a>

## Expose the same operations through npm

| Type | Requirement |
| --- | --- |
| ID | REQ-NODE-API |
| Status | Accepted |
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

---

<a id="01MAP9TW7KCHT2KPAH0424NFJG"></a>

## Derive the JSON result and the exit status from one outcome

| Type | Decision |
| --- | --- |
| ID | ADR-RESULT-OUTCOME |
| Status | Accepted |
| Contributes to | [GOAL-INTEGRATION](product.mara.md#01MAN066597S07J0H47SE1TGH7) |
| Justifies | [REQ-JSON](#01MAN08Z9MFEXTD88Y0J3CV9H4) |
| Justifies | [REQ-EXIT-STATUS](#01MAN08Z9Y08PNDQJEXHP2CQ0H) |
| Justifies | [REQ-FORMAT-VERSIONS](#01MAN08Z91Y1A71A8BTV44AY25) |

Each command builds one report value in the library. The binary prints it and exits with the status that the same value names.

| Field | Content |
| --- | --- |
| `report` | The report's name, such as `status`. |
| `version` | The version of this report. It covers every field of the object. |
| `outcome` | A stable code. Each code belongs to exactly one exit status. |
| `failure` | Present for a failure or refusal. It holds `reason`, `recovery`, and `previous_baseline`. |

`previous_baseline` is `intact`, `absent`, or `unverified`. Every other field belongs to the report. A request that Ripple cannot parse returns the report `usage` and exits with 1, because 2 means a refusal.

Each report, the database, the configuration, and the exit status contract has its own version. The constant lives in the module that owns the format. `capabilities` lists the versions of the formats this build reads or writes.

- One version for all reports would make every caller of `status` recheck after a change to the selection report.
- Choosing the exit status apart from the result would let the two disagree.

---

<a id="01MAPADW9Z9SXRXPCEW1ND6GNA"></a>

## Read the configuration from Cargo metadata

| Type | Decision |
| --- | --- |
| ID | ADR-CARGO-METADATA |
| Status | Accepted |
| Contributes to | [GOAL-INTEGRATION](product.mara.md#01MAN066597S07J0H47SE1TGH7) |
| Justifies | [REQ-FORMAT-VERSIONS](#01MAN08Z91Y1A71A8BTV44AY25) |
| Justifies | [REQ-INPUT-RULES](selection.mara.md#01MAN06ZC0V1V70D1DP820SEM9) |

Ripple reads its configuration from `[workspace.metadata.ripple]` in the workspace manifest. A project with a single crate can use `[package.metadata.ripple]`. The table holds `version = 1`, the path rules under `rule`, the declared environment and runtime inputs, and the files that the workspace builds under `built`. Reject an unknown field and name it.

```toml
[workspace.metadata.ripple]
version = 1

[[workspace.metadata.ripple.rule]]
paths = ["packages/**"]
filterset = "binary(host)"
```

Mara keeps its cargo-affected rules in the same place. Moving them means renaming the table, renaming `globs` to `paths`, and adding `version = 1`. An edit to a path rule leaves the collection context as it was. Declaring an input or a built file adds a name to the context, so the next comparison reports it.

- A separate `ripple.toml` would add a file to find in a nested workspace and a second place to look for test settings.

---

<a id="01MAPBKCSPSV2VRJE4QWBCCMC0"></a>

## Identify a build by the hash of its executable

| Type | Decision |
| --- | --- |
| ID | ADR-BUILD-IDENTIFIER |
| Status | Accepted |
| Contributes to | [GOAL-INTEGRATION](product.mara.md#01MAN066597S07J0H47SE1TGH7) |
| Justifies | [REQ-CAPABILITIES](#01MAN08Z9AX0DGZ4P0G3DTJ22Q) |

`capabilities` reports the SHA-256 of the running executable as `build`. Ripple reads the file through `/proc/self/exe`, so a version manager, a link, or a replaced file cannot make it describe another build.

| Field | Content |
| --- | --- |
| `release` | The Cargo package version. |
| `build` | `sha256:` and 64 hexadecimal digits. |
| `operations` | The commands this build can run. |
| `features` | Optional behavior of those commands. A caller treats a missing name as unsupported. |
| `formats` | The versions of `configuration`, `database`, `exit_status`, and each report under `reports`. |

List an operation or feature only when a command provides it. `child-coverage` joins the features together with `collect`.

- A Git revision would give two builds of an edited checkout the same identifier. It is also missing from a crates.io package.
- The linker's build ID depends on linker options, so some builds have none.
- Stripping an executable changes its hash. Such a copy counts as another build, which costs a full collection at most.

---

<a id="01MAPDTTQA4CX2DQXBVNKK5CDN"></a>

## Declare inputs in two lists

| Type | Decision |
| --- | --- |
| ID | ADR-DECLARED-INPUTS |
| Status | Accepted |
| Contributes to | [GOAL-TRUST](product.mara.md#01MAN06650NNJJYQSNCCFY5PRB) |
| Justifies | [REQ-CONTEXT](baseline.mara.md#01MAN0892BGT3V8GBS6Q82RV8S) |

The `ripple` table declares what tests depend on besides the build.

```toml
[workspace.metadata.ripple]
version = 1
environment = ["TMPDIR"]
runtime = ["souffle", "tools/schema.bin"]
```

`environment` names variables. `runtime` names programs and files. As in a shell, an entry without a slash is a program on `PATH`. An entry with a slash is a path from the reported root, or an absolute path. Ripple opens a relative path as given and does not remove `..`, because the directory before it can be a symbolic link. The value is the digest of the content and never holds the location. An absolute path stays visible in the name of the input, because the declaration is the name.

A file that the workspace builds from the code under test does not belong under `runtime`, because every build would change its digest. `built` declares it without comparing it, as ADR-BUILT-FILES says.

A test runs in the directory of its package, so a relative entry in `PATH` names another directory for each package. If the search for a declared program reaches such an entry, the inputs are unknown, and the error asks for the path of the program. A relative entry after the program has no effect.

An unset variable has the text value `unset`, and an absent file has `missing`. A variable that is set always has a digest, so an empty one or one that holds the word `unset` stays distinct. If Cargo's `[env]` table names the variable, the digest covers that entry too. The same holds for `PATH` and a declared program.

This protects a declared value under its own name only. Compiler flags are stored as readable text, so a declared `RUSTFLAGS` is digested as `env:RUSTFLAGS` and still readable as `compiler-flags`.

---

<a id="01MAPDTTQAG7TH2XTEFT026H25"></a>

## Report the state of a baseline and fail only without an answer

| Type | Decision |
| --- | --- |
| ID | ADR-STATUS-STATES |
| Status | Accepted |
| Contributes to | [GOAL-INTEGRATION](product.mara.md#01MAN066597S07J0H47SE1TGH7) |
| Justifies | [REQ-STATUS](#01MAN08ZA9WTAZCJ7N4VYMH8EY) |

The field `state` of the `status` report holds one of these codes. An inspection that reaches an answer succeeds, even if the answer is that no baseline fits.

| State | Meaning | Outcome |
| --- | --- | --- |
| `missing` | No file exists. | `success` |
| `usable` | The path base and every input match. | `success` |
| `incompatible` | At least one differs. `reasons` names each. | `success` |
| `unreadable` | Ripple cannot trust or open the file. `problem` holds a code. | `error` |

`missing` is reported without finding out the current inputs, because there is nothing to compare them with, and the collection that follows meets any error in them itself. With `--baseline`, this runs no tool. Without it, Ripple asks Cargo for the workspace, since the usual place is inside it.

If a baseline exists and Ripple cannot find out the current inputs, the outcome is `error` and the report has no `state`. The same holds if Git cannot read the current commit of a damaged repository. A repository without a commit is no error. The caller names the suite after `--`, with the options that it would give to nextest. `status` ignores only the options known to have no effect on the context.

- A failing exit status for a missing or incompatible baseline would look the same as a broken tool.

---

<a id="01MAPJPR6F1278MJTGXGQ6CYDT"></a>

## Name what stopped a collection

| Type | Decision |
| --- | --- |
| ID | ADR-COLLECT-REPORT |
| Status | Accepted |
| Enforcement | behavioral |
| Contributes to | [GOAL-INTEGRATION](product.mara.md#01MAN066597S07J0H47SE1TGH7) |
| Justifies | [REQ-REFRESH-OUTCOME](baseline.mara.md#01MAN08938BTGV3SSKN55W4D4B) |
| Justifies | [REQ-JSON](#01MAN08Z9MFEXTD88Y0J3CV9H4) |
| Justifies | [REQ-EXIT-STATUS](#01MAN08Z9Y08PNDQJEXHP2CQ0H) |

The field `result` of the `collect` report is `new-coverage`, `unchanged-coverage`, or `not-stored`. The first two mean that the baseline was replaced. They come with the fields that `status` reports about a baseline. Coverage is unchanged if the same tests have the same hits and gaps as in the previous baseline. The refresh point advances either way.

The report adds these fields. A list that does not apply is empty.

| Field | Results | Content |
| --- | --- | --- |
| `tests` | Stored | The number of tests in the baseline. |
| `ran` | Stored | The number of tests that ran in this collection. |
| `retained` | Stored | The number of tests that kept their earlier evidence. |
| `removed` | Stored | The stored tests that the build of a compatible baseline no longer has. Their evidence is gone from the baseline. |
| `losses` | Stored | The reason for each loss of coverage in a test that ran. |
| `fallback_paths` | All | The changed paths with the effect `unbounded`. They made `collect --diff` run the full eligible suite. |
| `silenced` | All | The changed files that path rules silenced, as `select` reports them. |
| `reasons` | All | Why the baseline does not fit, as `select` reports it. This too made `collect --diff` run the full eligible suite. |
| `hidden` | `not-stored` | The stored tests that need a refresh but that the request excludes or does not build. |

`fallback_paths`, `silenced`, and `reasons` are also there if the collection fails or is refused. They are empty for `collect --full` and if the collection stops before Ripple has compared the workspace with the baseline.

With `not-stored`, the field `cause` holds one of these codes. An error before Ripple knows the place of the baseline has no `result`.

| Outcome | Causes |
| --- | --- |
| `refused` | `dirty-checkout`, `conflicting-report`, `no-tests`, `changed-inputs`, `missing-results`, `no-usable-coverage`, `replaced-baseline`, `unreadable-baseline`, `missing-baseline`, `hidden-tests` |
| `tests-failed` | `tests-failed` |
| `error` | `invalid-workspace`, `unreadable-checkout`, `setup-failed`, `unknown-inputs`, `build-failed`, `discovery-failed`, `run-failed`, `storage-failed`, `interrupted` |

A run with a failed test is `tests-failed` even if other tests have no result, because nextest cancels the rest after a failure by default. It stores nothing.

A `collect --full` that runs no test is refused with `no-tests`, whether a baseline exists or not. A mistyped filter would otherwise replace a baseline with an empty one. `collect --diff` needs no such refusal, because a filter cannot remove a stored test. The nextest option `--no-tests` has no effect.

`missing-baseline` and `hidden-tests` come only from `collect --diff`. Without a baseline there is nothing to refresh, so the recovery is `cargo ripple collect --full`. The recovery from `hidden-tests` is to refresh with the options of the baseline or to collect in full. An incompatible baseline cannot confirm that a test is gone, so a deleted test counts as hidden there.

A baseline that Ripple may not read is `unreadable-baseline` for `collect --diff`, because a refresh starts from it. For `collect --full`, it is `storage-failed`, because Ripple cannot tell what it would replace.

`conflicting-report` means that nextest would write its JUnit report over the baseline, its lock file, its temporary file, or one of the names that SQLite uses beside it (`-wal`, `-journal`, and `-shm`). It also means that nextest would create a directory in the place of one of them, either on the way to the report or for its store, `<store.dir>/<profile>`. A path such as `<baseline>-wal/../junit.xml` counts, because nextest creates the directory before the `..`. The cause is the same if something other than a regular file, such as a named pipe or a directory, has the place of the report. Ripple does not open it. Ripple follows symbolic links and recognizes a hard link to an existing file. It does not recognize a link whose target exists only once nextest has created a directory on the way to it. The path counts as nextest finds it after it has created the missing directories, so `missing/../pipe` leads to `pipe`. Ripple checks before the build, and again right before each start of nextest, since a build script can change the configuration. Before nextest lists tests, the check covers only its store, because a listing writes no report. The check before the run uses the path where Ripple then expects the report. The check covers only this path, as Ripple reads it from the nextest configuration at the start of the run. It does not cover a configuration that changes after that, or any other file that nextest, a setup script, or a test writes.

`changed-inputs` lists the changed files in `paths` and the changed inputs in `inputs`, where `revision` stands for a new commit.

If Ripple cannot write the result of a successful collection, it exits with 1 and says on standard error that the new baseline was published and where. This is the one error after which the baseline is new.

The options after `--` are those of `cargo nextest run`. Ripple passes each to the build, the listing, or the run that takes it. An option that it does not know is an error, because the build could differ from the one that the user asked for. An option without its value, or a second value for an option that takes one, is an invalid request for `collect` and `status`. Ripple checks this before it reads a workspace.

---

<a id="01MAPPBZ8FS9AJPVB1PTZ1TCVB"></a>

## Answer a selection with the tests or with the reason for the full suite

| Type | Decision |
| --- | --- |
| ID | ADR-SELECT-REPORT |
| Status | Accepted |
| Enforcement | behavioral |
| Contributes to | [GOAL-INTEGRATION](product.mara.md#01MAN066597S07J0H47SE1TGH7) |
| Justifies | [REQ-SELECTION-REPORT](#01MAN08ZAK65TW097YNKWT505E) |
| Justifies | [REQ-RUN-PLAN](selection.mara.md#01MAN06ZCKEKQ5B22QH9RX7SWJ) |
| Justifies | [REQ-EXIT-STATUS](#01MAN08Z9Y08PNDQJEXHP2CQ0H) |
| Justifies | [REQ-JSON](#01MAN08Z9MFEXTD88Y0J3CV9H4) |

`cargo ripple select` takes `--baseline <path>` and the options for nextest after `--`, as `status` does. The field `selection` of its report is `tests` or `full-suite`.

With `tests`, the outcome is `success`. `tests` lists every selected test with its `package`, `binary`, `test`, and `reasons`. An empty list means that successful discovery found no affected test. The list can also hold every eligible test.

With `full-suite`, the outcome is `no-safe-selection`, the exit status is 4, and `tests` is absent. The caller runs the suite that it requested. `cause` holds one of these codes.

| Cause | Meaning |
| --- | --- |
| `missing-baseline` | No file exists. |
| `incompatible-baseline` | The path base or an input differs. `reasons` names each, as in `status`. |
| `other-format` | Another version of Ripple wrote the file. |
| `unbounded-change` | A changed path has the effect `unbounded`. |

A full-suite answer costs no build unless a path rule matches a changed path, because Ripple reads the baseline and compares the inputs before it asks nextest for the tests. With such a rule, nextest has to check the filterset, and that needs the build. A baseline that is damaged or cannot be opened is an `error`, as in `status`. So is a failed build, a failed listing, and a filterset that nextest rejects. On SIGINT or SIGTERM, Ripple stops the build and the listing and reports an `error`.

Whenever a baseline was read, the report holds its `baseline` file and `identity`. Whenever the inputs were compared, `changes` lists every changed path and `silenced` lists the files among them that path rules silenced.

| Field | Content |
| --- | --- |
| `path` | The path from the reported root. Bytes that are not UTF-8 appear as the replacement character. |
| `change` | `added`, `removed`, or `modified`. A rename appears as one of each. |
| `effect` | `harmless`, `tests`, `packages`, or `unbounded`. |
| `causes` | Why the effect is wider than `tests`, as stable codes. |
| `packages` | For `packages`, the names of the packages whose tests the change selects. |
| `covering_tests` | The number of stored tests with hits in the path. |
| `programs` | The programs that those tests ran, as `status` names them. |

Each entry of `silenced` holds the `path` and the `rules` that match it, named as in the reason of a test. The build depends on this file, because a crate compiles it in or a build script reads it, for example. Every matching rule has the filterset `none()`, and the rules removed packages or the full suite from what the change selects. A Rust file in the list can still select the tests that ran a changed function. [ADR-CHANGE-EFFECTS](selection.mara.md#01MAPPBZ8F4CDDH67B12DZZ5MC) describes when this happens. An empty list means that no rule removed anything that follows from the build.

A caller that knows more than Ripple can use `changes` to run less than the full suite after status 4. It then takes the responsibility for the paths that Ripple could not bound.

Each reason of a test holds its `reason` code. It also holds the `path` and the `items` of a changed function, the `rule` and `paths` of a path rule, the `gaps` of a coverage gap, or the `path` and `cause` of an uncertain change.

- Listing the eligible tests in a full-suite answer would need a build to say that everything runs.
- Status 0 with a flag for the full suite would let a caller that reads only `tests` run nothing.

---

<a id="01MAPTPSZ61V5WTH4HJNZDC40Q"></a>

## Report what ran beside what was selected

| Type | Decision |
| --- | --- |
| ID | ADR-RUN-REPORT |
| Status | Accepted |
| Enforcement | behavioral |
| Justifies | [REQ-RUN-PLAN](selection.mara.md#01MAN06ZCKEKQ5B22QH9RX7SWJ) |
| Justifies | [REQ-EXECUTED-SET](collection.mara.md#01MAP154GYZHCS0TBTJ73SC56G) |
| Justifies | [REQ-EXIT-STATUS](#01MAN08Z9Y08PNDQJEXHP2CQ0H) |
| Justifies | [REQ-JSON](#01MAN08Z9MFEXTD88Y0J3CV9H4) |
| Contributes to | [GOAL-INTEGRATION](product.mara.md#01MAN066597S07J0H47SE1TGH7) |

`cargo ripple run` takes `--baseline <path>` and the options for nextest after `--`, as `select` does. It builds and runs the tests as `cargo nextest run` would, without coverage instrumentation. Its report is named `run` and has version 1.

`baseline`, `identity`, `selection`, `cause`, `reasons`, `tests`, `changes`, and `silenced` hold what `select` reports for the same inputs. The report adds the results of the run.

| Field | Content |
| --- | --- |
| `executed` | The number of tests that nextest reported as run. |
| `failed` | The tests that failed after all retries. |
| `missing` | The planned tests without a result. |
| `unexpected` | The tests that ran outside the plan. |

Each listed test has its `package`, `binary`, and `test`. A list that does not apply is empty. If a run with a plan ends without a usable report from nextest, `executed` is 0 and `missing` names every planned test. An error that prevents a selection can leave out the fields of the report, as in `select`.

With `selection: tests`, the plan is the list in `tests`. With `selection: full-suite`, it is every eligible test. Before a full suite starts, Ripple writes the reason to standard error. An empty plan starts no test and succeeds, even if the options for nextest exclude every test of a full suite.

| Outcome | Exit status | When |
| --- | --- | --- |
| `success` | 0 | Every planned test passed. This includes an empty plan and a full suite. |
| `tests-failed` | 3 | A test failed. Other tests can then have no result, because nextest stops after a failure by default. |
| `error` | 1 | `select` would report an error, nextest could not run or failed without naming a test, or the run differs from its plan and no test failed. |

`run` never reports `no-safe-selection`, because it runs the full suite itself.

Ripple reads the results from nextest's JUnit report, as a collection does. If the profile writes no report, Ripple adds one in a private temporary directory, under a tool name that the caller does not use. It is an `error` if the report would conflict with the baseline or is not a regular file, as [ADR-COLLECT-REPORT](#01MAPJPR6F1278MJTGXGQ6CYDT) describes for `conflicting-report`. Nextest creates its store even to list the tests of a profile with a report. If that directory would take the place of the baseline or a file that belongs to it, `run` and `select` report an `error`. They check this right before each listing, since the first one builds the tests and a build script can change the configuration. No collection runner takes part, so nothing but its UUID tells a new report from an old one. If two runs of one profile write their report to the same file at the same time, Ripple can read the results of the other run.

On SIGINT or SIGTERM, Ripple stops the tools as a collection does and reports an `error`.

Rejected alternatives:

- Exit status 4 after a full suite that passed would make a caller run the suite twice.
- An `error` for a failed test beside missing ones would hide the failure behind the tests that nextest cancelled.

---

<a id="01MAPY1399CE0TVYCHJFFT18G9"></a>

## Return a report or a process error from every Node call

| Type | Decision |
| --- | --- |
| ID | ADR-NODE-API |
| Status | Accepted |
| Enforcement | behavioral |
| Contributes to | [GOAL-INTEGRATION](product.mara.md#01MAN066597S07J0H47SE1TGH7) |
| Justifies | [REQ-NODE-API](#01MAN08ZBC36FEG1DY4H1XT8W5) |
| Justifies | [REQ-JSON](#01MAN08Z9MFEXTD88Y0J3CV9H4) |
| Justifies | [REQ-FORMAT-VERSIONS](#01MAN08Z91Y1A71A8BTV44AY25) |

`@convesoft/ripple` exports one function for each command. Each function starts the packaged executable with `--json` and never throws for something that Ripple or its process did.

| Function | Command | Returns |
| --- | --- | --- |
| `capabilitiesSync()` | `capabilities` | A result |
| `statusSync(options)` | `status` | A result |
| `selectSync(options)` | `select`, which can build the tests | A result |
| `select(options)` | `select`, which can build the tests | A promise of a result |
| `run(options)` | `run` | A promise of a result |
| `collect(options)` | `collect --full` or `collect --diff`, as `mode` says | A promise of a result |

A result has one of two kinds.

| `kind` | Content |
| --- | --- |
| `report` | `report` is the object that the CLI prints, with the same field names. A refusal, a failed test, and a missing safe selection are reports. A request that Ripple cannot parse gives the report `usage`. |
| `process-error` | `error` says why there is no report to trust. It has a `code` and a `message`. |

| Error code | Meaning |
| --- | --- |
| `unsupported-platform` | No package exists for this operating system, architecture, and C library. A Linux system without glibc, such as one with musl, gives this error, and Ripple starts nothing. |
| `missing-executable` | The package for this platform is not installed. |
| `mismatched-executable` | The package for this platform has another version than `@convesoft/ripple`. The error holds both, as `version` and `expected`. |
| `not-started` | The operating system could not start the executable, for example in a directory that does not exist. |
| `cancelled` | The caller cancelled the call before Ripple could report. |
| `terminated` | A signal ended Ripple. |
| `no-report` | Standard output does not hold one JSON report in valid UTF-8. |
| `unsupported-version` | The report has a version that this package does not read. |
| `malformed-report` | The report has another name than expected, a field is missing or unknown or has an unknown code, or the fields are a combination that Ripple never reports. |
| `status-mismatch` | The exit status does not belong to the outcome in the report. |

The package checks the name and the version of a report first, then every field. An unknown field is an error, because the version covers every field and both parts come from one release. It also rejects fields that Ripple never reports together, such as `changes` without `identity`, a failed test in an `error` of `run`, or both reasons for a full suite in `collect`. A report with a byte that is not UTF-8 is an error too. Ripple itself writes the replacement character for such a path, so its reports stay valid. The TypeScript types derive from the same description that checks the fields. A test in the crate builds a sample of every variant and code of every report, and the package must accept each one.

| Option | Functions | Content |
| --- | --- | --- |
| `cwd` | All but `capabilitiesSync` | The directory to start in. The default is that of the Node process. |
| `env` | All but `capabilitiesSync` | The complete environment. The default is that of the Node process. |
| `baseline` | All but `capabilitiesSync` | The value of `--baseline`. |
| `nextestArgs` | All but `capabilitiesSync` | The options after `--`. |
| `output` | All but `capabilitiesSync` | Where the output of the tools goes: `inherit`, which is the default, or `ignore`. `select`, `run`, and `collect` also accept a function that receives each chunk of bytes. |
| `signal` | `select`, `run`, and `collect` | An `AbortSignal`. |

An abort sends SIGTERM to Ripple, which stops the tools and reports an `error`, as [ADR-INTERRUPTION](collection.mara.md#01MAPJPR6FYP7797QTKGQPR4YT) says. The commands `select` and `run` do the same as a collection on SIGINT or SIGTERM. The abort reaches Ripple even if another listener of the signal stops the event. A call whose signal is already aborted starts nothing. If Ripple has already finished, the caller gets that report. The promise settles only after Ripple has ended. A process that a tool left behind can delay it by one second at most. After a process error from `collect`, `statusSync` tells which baseline is there.

`@convesoft/ripple-linux-x64-gnu` and `@convesoft/ripple-linux-arm64-gnu` hold the executable for glibc. They are optional dependencies of `@convesoft/ripple` with its exact version, so a package manager installs only the one that fits. Without it, Node can find another release in a directory above, so each call compares the version of the package that it found with that of `@convesoft/ripple` and runs no other. This also works in a linked source workspace, whose manifest has no optional dependencies. The first release supports glibc only. The packaging script refuses a manifest whose version differs from that in Cargo. It also refuses an executable for another architecture and anything but a regular file, sets the executable mode, and checks what npm packed. The package is an ES module, which CommonJS callers such as nx-rust can load with `require`. All three packages need Node 26 or newer, the current LTS release.

Known limits:

- The version check cannot tell two different builds with the same version apart, such as a development build in a directory above when the optional dependencies were omitted.
- `select` has little output to stream. Ripple captures what Cargo and nextest print while they build and list the tests, and puts the message of a failed tool into the report.

Rejected alternatives:

- An exception for a refusal or a failed test would mix answers that the caller acts on with a broken installation.
- Types written by hand beside the parser could describe fields that nobody checks.
- Ignoring unknown fields would hide a change of a report until a caller misses the data.
- A schema library would add a runtime dependency for a few kinds of values.
- Killing Ripple at an abort would leave the tests that it started.
