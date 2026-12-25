---
title: Collect coverage from a workspace library that a non-Rust host loads
status: draft
type: feature
priority: deferred
tags:
  - deferred
blocked_by:
  - rpl-63hwft
  - rpl-ydm5vs
  - rpl-9ybw0t
created_at: 2026-12-25T10:48:37Z
---

A test that loads a workspace library through a host such as Node is selected when a function it reached changes, and not otherwise. Today such a library is covered only when a Rust target links it, so a workspace needs a path rule that selects every host test for any edit to the library's sources.

Mara is the evidence. Its 10 `mara::hosts` tests, 244 to 279 s of summed test time on x64, load the `cdylib`-only crate `mara-node` in Node. A rule selects all of them for any edit to the engine or CLI sources. Mara's side is `mara-ryb5rz`, a draft that waits for a Ripple release.

The timing is the first follow-up. The first release is what Mara and nx-rust need to switch tools, and cargo-affected at `c21ef98` does not cover this case either. The maintainer agreed on 2026-12-25 (rpl-ydm5vs), and ADR-CANDIDATES lists it as proposal 14. The tag and the block on rpl-9ybw0t follow from that.

See [ADR-CANDIDATES](../docs/product.mara.md), [REQ-INSTRUMENTATION, REQ-ATTRIBUTION, ADR-BUILD-IDS, RISK-LOST-CHILD](../docs/collection.mara.md), [RISK-INDIRECT-INPUTS](../docs/selection.mara.md).

## Before the code

- [x] Apply the maintainer's answer in rpl-ydm5vs. ADR-CANDIDATES has row 14 with timing "First follow-up".
- [ ] Amend REQ-INSTRUMENTATION and REQ-ATTRIBUTION, or add Draft requirements beside them. Both speak of tests and executables today. Say that a library no Rust target links is built with the collection's instrumentation, and that its hits count for the test whose host loaded it.
- [ ] Revise the tasks below from the findings in rpl-63hwft.

## Tasks

- [ ] Build each instrumented workspace library with the collection's instrumentation even when no Rust target links it.
- [ ] Report the path of each built library so the caller can put the file where its tests look. Version the format that carries it. The maintainer has not approved this addition to a public format. Ask once the investigation shows what the caller needs.
- [ ] Test a `cdylib` loaded by a non-Rust process next to the `dylib` case in `crates/cargo-ripple/tests/coverage_collection.rs`. A test that loads the library is selected when a function it reached changes. A test that does not reach the function is not selected.
- [ ] Keep an attempt incomplete when its host wrote no profile or named an unknown build ID.

WebAssembly loaded by a browser stays on explicit rules under RISK-INDIRECT-INPUTS. Hosts that are killed before they write a profile belong to rpl-ybj4e8.
