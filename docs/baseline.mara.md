<a id="01MAN0891WSQDB2B5J93Q2WGZ5"></a>

## Keep coverage and its context in one SQLite snapshot

| Type | Decision |
| --- | --- |
| ID | ADR-BASELINE |
| Status | Accepted |
| Contributes to | [GOAL-TRUST](product.mara.md#01MAN06650NNJJYQSNCCFY5PRB) |
| Justifies | [REQ-PATH-BASE](#01MAN08925C9F1M6GNRDQHDHZS) |
| Justifies | [REQ-CONTEXT](#01MAN0892BGT3V8GBS6Q82RV8S) |
| Justifies | [REQ-PUBLISH-BASELINE](#01MAN0892KPWN3XDEGWBFGMW79) |
| Justifies | [REQ-READ-ONLY](#01MAN0892VPGBYFAW1ZZRW3PVH) |
| Justifies | [REQ-BASELINE-IDENTITY](#01MAN08931BAS59BQG557JZEE8) |

A worktree needs a consistent copy of the tests, item hashes, coverage, and collection context. Keep those records together in a versioned SQLite database. Readers can identify the snapshot without reconstructing the evidence from individual tables.

A separate context file can come from a different collection. Updating a last-used timestamp during selection also makes an unchanged baseline look new to a concurrent reader. Give callers a read-only way to inspect the published snapshot.

---

<a id="01MAN08925C9F1M6GNRDQHDHZS"></a>

## Reuse a baseline in another directory

| Type | Requirement |
| --- | --- |
| ID | REQ-PATH-BASE |
| Status | Accepted |
| Contributes to | [GOAL-INTEGRATION](product.mara.md#01MAN066597S07J0H47SE1TGH7) |

Resolve stored paths, path rules, and changed paths against the same reported root. Use the repository root in Git, including for a nested Cargo workspace. Without Git, use the workspace root. Copying the baseline to a matching workspace at another absolute path preserves the selection. Reject a mixture of path bases.

---

<a id="01MAN0892BGT3V8GBS6Q82RV8S"></a>

## Check the inputs that make coverage reusable

| Type | Requirement |
| --- | --- |
| ID | REQ-CONTEXT |
| Status | Accepted |
| Contributes to | [GOAL-TRUST](product.mara.md#01MAN06650NNJJYQSNCCFY5PRB) |

Compare the collector build, instrumentation mode, toolchain, nextest version, and target. Check manifests, the lockfile, selected packages, enabled features, effective compiler flags, Cargo and nextest profiles, the variables that local build scripts name for Cargo, and declared environment and runtime inputs. Report which inputs differ. An incompatible context prevents both narrowing and incremental reuse.

For example, Mara declares `TMPDIR` and the Soufflé executable as inputs. A change to the number of test threads or retries alone preserves compatibility unless the caller declares it as an input.

---

<a id="01MAN0892KPWN3XDEGWBFGMW79"></a>

## Preserve the previous baseline until collection succeeds

| Type | Requirement |
| --- | --- |
| ID | REQ-PUBLISH-BASELINE |
| Status | Accepted |
| Contributes to | [GOAL-TRUST](product.mara.md#01MAN06650NNJJYQSNCCFY5PRB) |

Publish a replacement atomically after the build, tests, coverage checks, and save succeed. Readers and copies see one complete snapshot. A competing writer cannot overwrite a newer collection with stale results.

A refusal, failed build, failed test, interrupted collection, or failed write leaves the previous baseline intact. Report the cause and how to recover when the command can return a diagnostic.

---

<a id="01MAN0892VPGBYFAW1ZZRW3PVH"></a>

## Keep inspection and ordinary runs read-only

| Type | Requirement |
| --- | --- |
| ID | REQ-READ-ONLY |
| Status | Accepted |
| Contributes to | [GOAL-TRUST](product.mara.md#01MAN06650NNJJYQSNCCFY5PRB) |

The commands `status`, `select`, and `run` leave the baseline unchanged. They create no database, journal, `-wal`, or `-shm` file, even temporarily. Ripple adds no coverage instrumentation to ordinary runs.

---

<a id="01MAN08931BAS59BQG557JZEE8"></a>

## Detect a replacement between inspection and selection

| Type | Requirement |
| --- | --- |
| ID | REQ-BASELINE-IDENTITY |
| Status | Accepted |
| Contributes to | [GOAL-INTEGRATION](product.mara.md#01MAN066597S07J0H47SE1TGH7) |

Report the same baseline identity for the same published snapshot. A replacement that changes the comparison point, coverage, context, or executable evidence changes that identity, even at the same commit. A caller can compare the identity used for selection with the one it used for its cache key.

---

<a id="01MAN08938BTGV3SSKN55W4D4B"></a>

## Distinguish a successful refresh from a refusal

| Type | Requirement |
| --- | --- |
| ID | REQ-REFRESH-OUTCOME |
| Status | Accepted |
| Contributes to | [GOAL-INTEGRATION](product.mara.md#01MAN066597S07J0H47SE1TGH7) |
| Mitigates | [RISK-REPEATED-CHANGES](background.mara.md#01MAP10F11CWP1BBWFG9S1DM5B) |

Report whether collection stored new coverage, completed with unchanged coverage, or refused to replace the baseline. A write that updates some tests and leaves known gaps in others counts as new coverage.

Return success for a refresh with nothing to run or one that only confirms the same known gaps, provided every scheduled test passed. A new loss of coverage cannot count as unchanged. Coverage can stay unchanged while the comparison point advances. Refuse a full collection of a suite without tests, since it has nothing to store.

Report when the last successful refresh ran and which inputs it checked. In Git, distinguish that revision from the revisions that supplied the retained coverage.

---

<a id="01MAP10ZTGPDVVWCQHT77XATTB"></a>

## Compare changes from the last successful refresh

| Type | Decision |
| --- | --- |
| ID | ADR-REFRESH-POINT |
| Status | Accepted |
| Contributes to | [GOAL-FOCUSED-TESTS](product.mara.md#01MAN0664NQS8MCDD26R0PZBJ7) |
| Contributes to | [GOAL-TRUST](product.mara.md#01MAN06650NNJJYQSNCCFY5PRB) |
| Justifies | [REQ-DIFF-COLLECTION](collection.mara.md#01MAN07Q56SNJGRH3M0TEGD9B7) |
| Justifies | [REQ-REFRESH-OUTCOME](#01MAN08938BTGV3SSKN55W4D4B) |
| Justifies | [REQ-WORKSPACE-CHANGES](selection.mara.md#01MAN06ZBG5DTM75EK74RT8V5W) |
| Justifies | [REQ-STATUS](interface.mara.md#01MAN08ZA9WTAZCJ7N4VYMH8EY) |

Use one comparison point for the whole baseline. In Git, use the revision of the last successful refresh. Without Git, use the corresponding snapshot of input paths and content. Keep each test's original collection revision and item hashes as evidence of what it ran.

Before advancing the comparison point, account for every test in the baseline's scope. Rerun affected tests and retain valid evidence for unaffected tests. A filter that hides a test cannot establish that the test was unaffected.

If an input change makes incremental reuse unsafe, Ripple chooses a full collection and names the paths that caused it. If the context or the path base differs, it names those inputs instead. Publish the comparison point and coverage together. A failure leaves both intact.

Comparing all paths against old collection revisions can bring back a change that a refresh already handled. Rewriting every test's collection revision would falsely suggest that each test ran again.

---

<a id="01MAP9TW7J6NF0EY57MA5Y557R"></a>

## Read and publish the baseline as one value

| Type | Decision |
| --- | --- |
| ID | ADR-BASELINE-VALUE |
| Status | Accepted |
| Contributes to | [GOAL-TRUST](product.mara.md#01MAN06650NNJJYQSNCCFY5PRB) |
| Justifies | [REQ-PATH-BASE](#01MAN08925C9F1M6GNRDQHDHZS) |
| Justifies | [REQ-PUBLISH-BASELINE](#01MAN0892KPWN3XDEGWBFGMW79) |
| Justifies | [REQ-READ-ONLY](#01MAN0892VPGBYFAW1ZZRW3PVH) |

The `baseline` module owns one value that holds everything a snapshot stores.

| Part | Content |
| --- | --- |
| Path base | The Cargo workspace relative to the reported root. |
| Context | The named inputs of the collection. |
| Refresh point | The time, the Git revision when there is one, the digest and Rust items of every input, and the paths that each build script reads. |
| Compiled files | For each input without the extension `rs` that the compiler read, each symbolic link on the way to a compiled file, and each Rust file that another package than the nearest one compiled, the directories of the packages that compiled it. For each link, also its target and whether Rust lies behind it. |
| Tests | For each test, its coverage, the programs it ran, and the collection that supplied both. |

A test's coverage is complete, incomplete with the hits that survived, or missing. Take the union of the hits of all attempts. Call the coverage complete only if every attempt recorded all its profiles and every hit names a compiled file under the root. A hit in the active toolchain's own standard library, such as one from `thread_local!`, names no file of the user. It counts against this unless the conditions below hold. Store each gap as a fixed code. Incomplete or missing coverage always names at least one gap, and the model cannot hold it without one. Otherwise a test could count as incomplete with no reason to report. A diagnostic that names a local file or a process stays in the output of the collection. Each test names its own collection revision, so a later refresh can keep old evidence beside new evidence. After a full collection every test names the refresh point.

Such a hit does not name the code behind it. Ignore it only if every check below passes, so that an edit to that code selects the test as an uncertain change under [ADR-CHANGE-EFFECTS](selection.mara.md#01MAPPBZ8F4CDDH67B12DZZ5MC). If a check fails or cannot run, the gap stays.

| Condition | Checked | Assumed |
| --- | --- | --- |
| The path belongs to the toolchain | The compiler in the sysroot reports its commit. The path lies in the library directory of that commit, or in the sources installed in that sysroot, outside the root. | The compiler reports its own commit. |
| No path was renamed | The compiler wrapper recorded the compilation of each local artifact of this build. No setting names a compiler or another wrapper, the compiler lies in a toolchain, and no argument can rename a path. | The compiler in the toolchain is a real one. |
| The baseline holds each source | Every file that the compiler lists exists and is an input of the baseline. So is every symbolic link under the root on the way to it. | Generated code follows from inputs that Ripple traces. |
| An edit selects the package | The package nearest above each source compiles it, or there is none and the full suite runs. No compiled file without the extension `rs` invokes a macro. | No path rule with the filterset `none()` silences a file that affects a test. |
| A line shift shows | `thread_local!` counts as a macro that can observe its position. No local source gives the name of a trusted standard macro to another macro, by a definition, a rename, or `#[macro_use]` on another crate. | No other crate exports a macro under such a name that declares a thread-local variable. |
| The test ran only its own package | The profiles of all attempts in this collection name only programs of the test's package. | The attempts show every program that the result depends on. |

These cases stay unnoticed:

- Someone disguises user code as the standard library on purpose, for example with a toolchain whose compiler is a script that renames paths.
- A build script generates code from an input that a rule with the filterset `none()` silences, and `select` names it.
- A build script generates code from an input that [ADR-CHANGE-EFFECTS](selection.mara.md#01MAPPBZ8F4CDDH67B12DZZ5MC) names as a limit, or from a variable that only the script of a registry or Git dependency names. `rpl-1zfnmr` and `rpl-cebm7m` track this for every test.
- An edit changes a constant in an included file without the extension `rs`, or a symbolic link then leads to another such file. No test has hits under the changed path, and every path rule that matches it has the filterset `none()`. The rules then silence the path, and `select` names it.
- A refresh runs a test again, and the test reuses what a program of another package left earlier. `rpl-0y4z4e` tracks this for every test.

Collection builds the value and the store publishes it whole. No operation updates a published snapshot. A reader takes either the header or the whole value. The header holds the format version, identity, path base, context, and refresh point. It also lists the retained collection revisions, the tests with gaps, and the observed programs, which is everything `status` reports. SQL stays inside the store.

The baseline lives at `target/ripple/baseline.sqlite` under the Cargo workspace unless `--baseline <path>` names another file. `cargo clean` removes it with the other build outputs.

- Updating rows test by test would let a failed step leave evidence from two collections in one file.
- A store that exposes its tables would tie selection and reports to the schema.

---

<a id="01MAP9TW7KQTFW1YVWPPFAKEYG"></a>

## Derive the baseline identity from its evidence

| Type | Decision |
| --- | --- |
| ID | ADR-EVIDENCE-IDENTITY |
| Status | Accepted |
| Contributes to | [GOAL-INTEGRATION](product.mara.md#01MAN066597S07J0H47SE1TGH7) |
| Justifies | [REQ-BASELINE-IDENTITY](#01MAN08931BAS59BQG557JZEE8) |
| Justifies | [REQ-PUBLISH-BASELINE](#01MAN0892KPWN3XDEGWBFGMW79) |

The identity is a SHA-256 digest of the database format version, path base, context, comparison point, and every test's evidence, in one canonical order. The comparison point includes the stored items of each Rust file, the packages in the row for compiled files, and what the baseline holds about each link on the way to a compiled file, since they decide what a later comparison finds. It leaves out the time of the refresh and every local path, with one exception. A link that names an absolute target below the root counts as the relative link to the same place, so equal checkouts agree. An absolute target outside the root is kept as the link names it. The model computes it. No caller can set it.

The store writes the identity into the header, so `status` reads it without loading the coverage. Loading the whole value recomputes the identity and rejects a snapshot that does not match.

A writer names the identity it started from, or states that there was no baseline. The store refuses to publish if the current baseline has another identity. This stops a stale writer without a clock or a counter.

- A random ID for each publication would change the caller's cache key when a rerun finds the same evidence. It would also hide a damaged file.
- A digest of the file's bytes would need a full read for each `status`. SQLite can also store the same rows as different bytes.

---

<a id="01MAP9TW7KW2SQDD2QYVPJX44R"></a>

## Record the collection context as named inputs

| Type | Decision |
| --- | --- |
| ID | ADR-CONTEXT-INPUTS |
| Status | Accepted |
| Contributes to | [GOAL-TRUST](product.mara.md#01MAN06650NNJJYQSNCCFY5PRB) |
| Justifies | [REQ-CONTEXT](#01MAN0892BGT3V8GBS6Q82RV8S) |

The context maps the name of an input to its value. Ripple defines the names for the collector build, instrumentation mode, toolchain, nextest version, target, manifests, lockfile, packages, features, compiler flags, Cargo profile, nextest profile, other options, and the rest of Cargo's configuration. A declared environment variable or runtime file adds a name of its own. So does a file declared under `built`, with the text value `declared`, because Ripple does not compare the file itself. A variable that a build script of a local package names with `rerun-if-env-changed` has the name `build-env:<name>`, apart from a declared `env:<name>`.

Store a value as text only if Ripple knows the option or setting by name and knows that it holds no secret. These are the tool versions, host, target, packages, features, and the names of the Cargo and nextest profiles. So are the compiler, wrapper, and linker settings, which name one program each, and the known sources of compiler flags, which must hold no secret. Everything else is a digest:

- The content of a file, and the value of every variable that is declared or that a build script names.
- The value of an option that Ripple does not know, with the word after it, and every `--config` argument.
- The command of a runner, every setting of a Cargo profile, and every other Cargo setting or variable.

The name of the option, setting, or variable stays readable, so a mismatch says what changed. Do not put a secret in a name. When `cargo metadata` or `cargo config get` fails for a request with `--config`, Cargo's message can repeat the argument. The error then holds the command and its exit status, and asks the user to run the command to see the message.

Record what decides an input without resolving it. A value lists every option, variable, and setting that can influence the input, each as given. Any change to one of them is a mismatch, even if the setting has no effect. Cargo and nextest answer what they can, such as the merged configuration, the default members, and the path dependencies. The packages are an input because Cargo unifies the features of the packages it builds together. They include the directory of the current manifest, because resolver 1 also enables features through that package. The reported root appears as `<root>`, so equal checkouts in two places agree. A relative path of a program or an `[env]` entry follows the directory it starts from, and otherwise stays as given. Only a setting that Cargo reads as a path counts as one. The end of a name such as `CARGO_ENV_APP_LINKER` does not make it one. Removing `..` could name another file, because the directory before it can be a symbolic link.

Include by default and exclude by name. An option of the request that Ripple does not know goes into `options`. So does every `--config` argument, with the content of the file it names and of the files that one includes. The merged configuration does not show whether `--config` or a file set a value, but a variable overrides only the file. A Cargo setting that no other input holds goes into `cargo-configuration`, whether a file, `--config`, or a `CARGO_*` variable sets it. An empty table is a setting too, since it can replace a build script. The code keeps one list of options and one of settings that change neither what a test compiles nor how it runs, such as retries, test filters, and colors. For profiles, overrides, and setup scripts, the code also lists the settings of nextest's JUnit report that nextest reads there and that change no result, such as the path. Any other JUnit setting counts, also in a tool configuration. One is `flaky-fail-status`, because it can make the report show a failed test as passed, and Ripple reads results from the report. The order in which a file defines its setup scripts counts, because nextest starts them in that order and a script can depend on an earlier one. This includes the old table name `[script.<name>]`, and tool configurations count in the order of their options. The order of the keys in any other table does not count, because nextest does not observe it. The address of a registry is on the list of settings, because the checksums in the lockfile fix the content of each registry crate. A replaced source counts, since it can hold another revision of a Git dependency, which has no checksum. A request for tests from an earlier build, such as `--archive-file`, is an error, because its options and files do not describe that build.

The context covers the build request, the tool versions, the configuration of Cargo and nextest, the manifests and lockfile, and the declared inputs. It does not cover everything else that a test can read:

- For a wrapper, linker, or runner, record which program the setting names and the directory a relative path starts from, but not the content. A compiler wrapper at an absolute path outside the reported root counts by its file name alone. A compiler cache has another place on each machine, and its full path would keep a copied baseline from being reused. Two programs of one name outside the root therefore look equal. A path that reaches the root through a link is inside it. A wrapper that a `--config` argument sets counts as given, like every such argument. The same holds for a script of nextest. Inside the reported root, a change to the program is a change to the workspace, which [REQ-INPUT-RULES](selection.mara.md#01MAN06ZC0V1V70D1DP820SEM9) and [REQ-UNCERTAIN-CHANGES](selection.mara.md#01MAN06ZC8GHAHRNZH1DWM83SG) handle. Outside the root, the user declares the program under `runtime`.
- The configuration of a nextest setup script is an input. A value that the script computes when it runs is not.
- The user declares any other variable that a test or a build script reads under `environment`. This includes one that a build script reads without naming it, and one that only the script of a registry or Git dependency names.

Only `cargo -Zunstable-options config get` shows the merged configuration, and Cargo can change that command. If it fails or its answer is not a table, the inputs are unknown. `status` then reports an `error`, never `usable`.

Only a build shows which variables the build scripts name. A collection takes the names from the output that Cargo keeps of each script, also of one that did not run again. Every other command compares the variables that the baseline names. A changed value makes the baseline incompatible instead of selecting the package of the script. No path changed, and the script can then read a file that the baseline does not know.

Every source that can decide what the script sees counts, whichever one Cargo picks:

- `build-env:<name>` holds a digest of the variable of the process, or the text `unset`, so an unset variable differs from an empty one.
- `cargo-configuration` and `options` hold every entry of Cargo's `[env]` table with its `force` and `relative`, and every `CARGO_ENV_*` variable. Ripple does not work out which of them belongs to which variable. Its rules for that, such as the exact spelling of a key, are easy to get wrong.
- A change to one source makes the baseline incompatible, even if the script sees the same value. That only costs time. The variable of the process counts although a forced entry wins, and so does one such as `TARGET`, which Cargo sets for the script itself.
- A path below the reported root appears as `<root>`, as in every input. A `<root` that the value itself holds is stored as `<root-text`, so the text `<root>/a` differs from the path. A `CARGO_ENV_*` value that is not UTF-8 is stored by its bytes, apart from every text.
- Cargo and rustup set some variables for a subcommand, such as `CARGO` and `RUSTUP_TOOLCHAIN`. If a script names one, `cargo ripple` and a direct start of `cargo-ripple` can see two values. The baseline then does not fit, which only costs time.
- Ripple sees the variables that it gets itself. If `CARGO` names a wrapper that sets or changes such a variable, Cargo sees another value, and a change to it goes unnoticed. Declare the variable that the wrapper takes the value from under `environment`, or set the value before Ripple starts.

Cargo takes a value that is not UTF-8 for an unset variable, but the script sees it. Cargo can then reuse what the script made from another value. So no baseline describes a build whose scripts name such a variable, also if an entry wins over it. `status`, `select`, and `run` find the baseline incompatible, with the text value `not UTF-8`. A collection stops after the build and before any test, with the cause `unknown-inputs`, and keeps the stored baseline. Such a variable that no script names changes nothing.

One limit remains. A collection under such a value leaves the output of the script in the private build directory, whether it is refused, interrupted, or fails to build. Once the variable is unset, Cargo reuses that output, as it does in its own target directory, and the next baseline can then describe the wrong code. Ripple deletes nothing by itself. The refusal names the directory and says to delete it before the next collection. After an interrupted or failed build, the user must know to do the same with the `build-*` directories in `target/ripple`.

Two contexts are compatible when the maps are equal. The comparison returns each name whose value differs or exists on one side only. The database and the status report hold a list of names and values, so a new input changes neither format. A baseline collected before the input existed lacks the name and counts as incompatible. The thread count and retries have no name unless the caller declares one.

Digest each manifest after parsing it and removing its `metadata` tables. Cargo ignores them when it builds, and Ripple reads its own configuration from one, so editing a path rule keeps the baseline compatible. Include the path dependencies outside the workspace, since the lockfile does not show their features. Follow the `[patch]` tables and `paths` overrides of Cargo's configuration in the same way. Digest the parsed lockfile too, so its line endings do not count.

- A field for each input would change the schema, the report, and the comparison whenever an input is added.
- One digest of all inputs could not say which input differs.
- Working out which setting wins would repeat the rules of Cargo and nextest. A wrong guess reports `usable` for a build that runs other code, and tests are lost without notice.
- A list of the options and settings that count would ignore each one it lacks, with the same result.
- Working out the value that a build script sees failed three times: on `relative`, on `CARGO_ENV_*`, and on the spelling of keys. Each time Ripple left out a failing test.
- A private directory of its own for builds with a variable that is not UTF-8 must be emptied before each build. That deletes what a link or a baseline placed there leads to, and compiles everything again, for a rare environment.

---

<a id="01MAPBNWWZR7MX02QESFA8HXSA"></a>

## Replace the baseline with a rename under a lock

| Type | Decision |
| --- | --- |
| ID | ADR-PUBLISH-RENAME |
| Status | Accepted |
| Contributes to | [GOAL-TRUST](product.mara.md#01MAN06650NNJJYQSNCCFY5PRB) |
| Justifies | [REQ-PUBLISH-BASELINE](#01MAN0892KPWN3XDEGWBFGMW79) |
| Justifies | [REQ-READ-ONLY](#01MAN0892VPGBYFAW1ZZRW3PVH) |
| Justifies | [REQ-FORMAT-VERSIONS](interface.mara.md#01MAN08Z91Y1A71A8BTV44AY25) |

A writer takes an exclusive lock on `<baseline>.lock`, loads the whole current baseline, and compares its identity with the one it started from. The stored identity alone would let a writer replace a baseline whose evidence is damaged. It then writes a new database under the name `.<baseline>.partial` in the same directory, loads it back, flushes it, and renames it over the baseline. The lock file stays. The kernel releases the lock when the writer exits, even after a crash. A lock file that is a symbolic link is refused. A writer removes its own temporary file if it fails. One that is killed leaves its file behind, and the next writer that gets past the comparison replaces it, so at most one is ever left. The temporary name belongs to Ripple, as `<baseline>.lock` does. Another baseline, a link, or a report that someone keeps under that name is lost at the next publication. Every writer creates the file under the lock and holds the lock until the rename, so whatever the holder of the lock finds at that name belongs to no running writer. It removes that file without looking at its content or following a link, and creates its own only if nothing has taken the name since. If it cannot remove what is there, for example a directory, or finds a `-wal` or `-journal` file with content beside the temporary name, it fails and leaves the baseline as it was. It removes no file under any other name. Readers and refused writers remove nothing. If the path is a symbolic link, the writer publishes to the file the link names, even if that file does not exist yet.

A published file never changes, so readers take no lock. They open it in SQLite's immutable mode, which creates no journal, `-wal`, or `-shm` file. Immutable mode ignores a write-ahead log or a rollback journal, so a reader could miss a commit or see half of one. Ripple leaves neither beside a baseline. If another program left a `-wal` or `-journal` file with content there, reading and publishing refuse and name that file. The error tells the user to close that program, or to move both files away and collect again. Ripple looks for these files before and after each read and again just before the rename. A program that writes to the baseline between those checks can still go unnoticed, since it takes no part in the lock.

A reader or a copy that started before the rename keeps the previous file.

Refuse to replace a file that is damaged, has another format version, or is not a Ripple database. It has no identity that the writer could have started from, and it can belong to a newer Ripple or another program. The error tells the user to move it away or name another path. A file that SQLite cannot open or read, for example because its path is too long, is reported as an access failure and never as damage.

The lock makes the comparison and the rename one step for every other writer, and the rename is the only step a reader can see. Tests with competing writers and interrupted writes cover the remaining orders, so there is no formal model. Reconsider one if a writer updates a published file, publishes without the lock, or shares the directory through a file system without working locks. Removing the lock file during a publication, for example with `cargo clean`, also removes the guard against a second writer. The second writer can then replace the first one's temporary file. Just before the rename, a writer therefore checks that the temporary name still leads to the file it created, by device and inode. If not, it fails and leaves both the baseline and the other file alone. A small window remains between this check and the rename, in which the first writer can still publish the second one's unfinished file. A writer that fails has the same window between its check and the removal of its file.

- A transaction in the published database needs a journal beside it. A copy made during the transaction could miss the journal.
- A lock on the baseline itself stops working once a rename replaces the file.
- Random temporary names would need a search of the directory to find what a killed writer left. A file that a user or another baseline owns can match any such pattern, even with Ripple's content.
