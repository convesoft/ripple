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
| Status | Draft |
| Contributes to | [GOAL-INTEGRATION](product.mara.md#01MAN066597S07J0H47SE1TGH7) |

Resolve stored paths, path rules, and changed paths against the same reported root. Use the repository root in Git, including for a nested Cargo workspace. Without Git, use the workspace root. Copying the baseline to a matching workspace at another absolute path preserves the selection. Reject a mixture of path bases.

---

<a id="01MAN0892BGT3V8GBS6Q82RV8S"></a>

## Check the inputs that make coverage reusable

| Type | Requirement |
| --- | --- |
| ID | REQ-CONTEXT |
| Status | Draft |
| Contributes to | [GOAL-TRUST](product.mara.md#01MAN06650NNJJYQSNCCFY5PRB) |

Compare the collector build, instrumentation mode, toolchain, nextest version, and target. Check manifests, the lockfile, enabled features, effective compiler flags, Cargo and nextest profiles, and declared environment and runtime inputs. Report which inputs differ. An incompatible context prevents both narrowing and incremental reuse.

For example, Mara declares `TMPDIR` and the Soufflé executable as inputs. A change to the number of test threads or retries alone preserves compatibility unless the caller declares it as an input.

---

<a id="01MAN0892KPWN3XDEGWBFGMW79"></a>

## Preserve the previous baseline until collection succeeds

| Type | Requirement |
| --- | --- |
| ID | REQ-PUBLISH-BASELINE |
| Status | Draft |
| Contributes to | [GOAL-TRUST](product.mara.md#01MAN06650NNJJYQSNCCFY5PRB) |

Publish a replacement atomically after the build, tests, coverage checks, and save succeed. Readers and copies see one complete snapshot. A competing writer cannot overwrite a newer collection with stale results.

A refusal, failed build, failed test, interrupted collection, or failed write leaves the previous baseline intact. Report the cause and how to recover when the command can return a diagnostic.

---

<a id="01MAN0892VPGBYFAW1ZZRW3PVH"></a>

## Keep inspection and ordinary runs read-only

| Type | Requirement |
| --- | --- |
| ID | REQ-READ-ONLY |
| Status | Draft |
| Contributes to | [GOAL-TRUST](product.mara.md#01MAN06650NNJJYQSNCCFY5PRB) |

The commands `status`, `select`, and `run` leave the baseline unchanged. They create no database, journal, `-wal`, or `-shm` file, even temporarily. Ripple adds no coverage instrumentation to ordinary runs.

---

<a id="01MAN08931BAS59BQG557JZEE8"></a>

## Detect a replacement between inspection and selection

| Type | Requirement |
| --- | --- |
| ID | REQ-BASELINE-IDENTITY |
| Status | Draft |
| Contributes to | [GOAL-INTEGRATION](product.mara.md#01MAN066597S07J0H47SE1TGH7) |

Report the same baseline identity for the same published snapshot. A replacement that changes the comparison point, coverage, context, or executable evidence changes that identity, even at the same commit. A caller can compare the identity used for selection with the one it used for its cache key.

---

<a id="01MAN08938BTGV3SSKN55W4D4B"></a>

## Distinguish a successful refresh from a refusal

| Type | Requirement |
| --- | --- |
| ID | REQ-REFRESH-OUTCOME |
| Status | Draft |
| Contributes to | [GOAL-INTEGRATION](product.mara.md#01MAN066597S07J0H47SE1TGH7) |
| Mitigates | [RISK-REPEATED-CHANGES](background.mara.md#01MAP10F11CWP1BBWFG9S1DM5B) |

Report whether collection stored new coverage, completed with unchanged coverage, or refused to replace the baseline. A write that updates some tests and leaves known gaps in others counts as new coverage.

Return success for an empty plan or a refresh that only confirms the same known gaps, provided every scheduled test passed. A new loss of coverage cannot count as unchanged. Coverage can stay unchanged while the comparison point advances.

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

If an input change makes incremental reuse unsafe, Ripple chooses a full collection and names the paths that caused it. Publish the comparison point and coverage together. A failure leaves both intact.

Comparing all paths against old collection revisions can bring back a change that a refresh already handled. Rewriting every test's collection revision would falsely suggest that each test ran again.
