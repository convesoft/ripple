<a id="01MAN09V1KJ2AXCN5Z3KAAWCZX"></a>

## Start with a new implementation

| Type | Decision |
| --- | --- |
| ID | ADR-INDEPENDENT-IMPLEMENTATION |
| Status | Accepted |
| Contributes to | [GOAL-TRUST](product.mara.md#01MAN06650NNJJYQSNCCFY5PRB) |
| Justifies | [REQ-ITEM-CHANGES](selection.mara.md#01MAN06ZB972HFNQC4XVCT8KGG) |
| Justifies | [REQ-PUBLISH-BASELINE](baseline.mara.md#01MAN0892KPWN3XDEGWBFGMW79) |

Use [cargo-affected at `c21ef98`](https://github.com/max-sixty/cargo-affected/tree/c21ef98769aa5b4d3b2d420293422c8a1e35c2b3) and nextest as references for edge cases. Retain per-test attribution, build fingerprints, and coverage of started executables. Design the selector and persistence around Rust item hashes from the start.

The old selector depends on Git line numbers. Maintaining a fork would tie Ripple to that model. Collect a fresh Ripple baseline when switching tools. Leave the cargo-affected database untouched.

---

<a id="01MAN09V1WKZC48F0R09B7CMGW"></a>

## Keep the Rust library and command in one Cargo package

| Type | Decision |
| --- | --- |
| ID | ADR-WORKSPACE |
| Status | Accepted |
| Contributes to | [GOAL-INTEGRATION](product.mara.md#01MAN066597S07J0H47SE1TGH7) |

Use the `cargo-ripple` package under `crates/` for the library and binary targets. The library owns collection, storage, and selection. The binary handles arguments, output, and the target runner. Keep the TypeScript API and npm packaging under `packages/ripple/`.

A binary alone makes the core harder to reuse. A separate library package would require another crates.io release. Split it out if a consumer needs an independent dependency or release cycle.

---

<a id="01MAN09V23GB1CSB5NK4ZA70ZP"></a>

## Ship the native executable through npm

| Type | Decision |
| --- | --- |
| ID | ADR-NODE-DISTRIBUTION |
| Status | Accepted |
| Contributes to | [GOAL-INTEGRATION](product.mara.md#01MAN066597S07J0H47SE1TGH7) |
| Justifies | [REQ-NODE-API](interface.mara.md#01MAN08ZBC36FEG1DY4H1XT8W5) |
| Justifies | [REQ-PLATFORMS](interface.mara.md#01MAN08ZBME95VBTAQZP871PSZ) |
| Justifies | [REQ-JSON](interface.mara.md#01MAN08Z9MFEXTD88Y0J3CV9H4) |

Distribute the same Rust program in platform packages. The TypeScript API invokes it directly and reads the versioned result. The executable can also act as nextest's target runner. If the executable crashes, the Node process can report the failure.

A Node-API addon would avoid a process launch but still need an executable for collection. Consider it if repeated baseline inspection accounts for a substantial share of Nx task hashing time. Start with Mara's two Linux architectures. Leave macOS and Windows support for later.

---

<a id="01MAN16G4B3TK037YZVDPT9KWQ"></a>

## Separate identities from the results of one build

| Type | Decision |
| --- | --- |
| ID | ADR-SHARED-IDENTITIES |
| Status | Accepted |
| Enforcement | Structural |
| Contributes to | [GOAL-TRUST](product.mara.md#01MAN06650NNJJYQSNCCFY5PRB) |
| Justifies | [REQ-TEST-SCOPE](selection.mara.md#01MAN06ZBRWNE7Q7225458V7JV) |
| Justifies | [REQ-ATTRIBUTION](collection.mara.md#01MAN07Q5Q8C5GYXP0QBGJARSX) |
| Justifies | [REQ-ITEM-CHANGES](selection.mara.md#01MAN06ZB972HFNQC4XVCT8KGG) |

Source analysis, nextest discovery, and the build can produce their records independently. Join those records by value. Numeric IDs from a shared registry would depend on registration order and require all three producers to share state.

- Identify a Rust item by its source path relative to the chosen root and its qualified name, including the enclosing module or implementation. Keep the content hash and source span on the observed item. Two methods can have the same body.
- Identify a test binary by the workspace package name and the opaque binary ID from nextest. Add the test name to identify a case. Keep retries separate from the case identity.
- Distinguish a test binary from a workspace executable, even when both have the same name. Identify the executable by package and target name. Keep the local path on the build artifact so a worktree move preserves its identity.

These keys describe the Rust values shared during collection. The database and JSON formats have their own versions.
