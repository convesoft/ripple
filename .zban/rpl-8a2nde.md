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

Mara prompted this issue and gains little from it. Its 10 `mara::hosts` tests run the `cdylib`-only crate `mara-node` in Node, and a rule selects all of them for any edit to the engine or CLI sources. Coverage of the addon could narrow at most one of them, `library_timing`, which took 5 s of 244 s on x64. That gain is not established. `library_parity` also loads the browser package, `library_daemon` ends daemons with `SIGKILL`, and `library_types` never loads the addon. Every collection would pay for an instrumented build of the addon. The Mara thread recommends cancelling Mara's issue `mara-ryb5rz`.

The feature therefore stands on its merit for any workspace whose tests load a library in a non-Rust host. The maintainer decided on 2026-12-25 (rpl-ydm5vs) to keep it on that merit. Mara's small gain lowers its priority and nothing else.

ADR-CANDIDATES lists it as proposal 14 with timing "Investigate later". cargo-affected at `c21ef98` does not cover this case either. It comes after the first release, hence the tag and the block on rpl-9ybw0t.

See [ADR-CANDIDATES](../docs/product.mara.md), [REQ-INSTRUMENTATION, REQ-ATTRIBUTION, ADR-BUILD-IDS, RISK-LOST-CHILD](../docs/collection.mara.md), [RISK-INDIRECT-INPUTS](../docs/selection.mara.md).

## Before the code

- [x] Apply the maintainer's answer in rpl-ydm5vs. ADR-CANDIDATES has row 14.
- [ ] Get the maintainer's approval for the wording of each requirement change and for a release to schedule this in.
- [ ] Amend REQ-INSTRUMENTATION and REQ-ATTRIBUTION, or add Draft requirements beside them. Both speak of tests and executables today. Say that a library no Rust target links is built with the collection's instrumentation, and that its hits count for the test whose host loaded it.
- [ ] Revise the tasks below from the findings in rpl-63hwft.

## Tasks

- [ ] Build each instrumented workspace library with the collection's instrumentation even when no Rust target links it.
- [ ] Report the path of each built library so the caller can put the file where its tests look. Version the format that carries it. The maintainer has not approved this addition to a public format. Ask once the investigation shows what the caller needs.
- [ ] Test a `cdylib` loaded by a non-Rust process next to the `dylib` case in `crates/cargo-ripple/tests/coverage_collection.rs`. A test that loads the library is selected when a function it reached changes. A test that does not reach the function is not selected.
- [ ] Keep an attempt incomplete when its host wrote no profile or named an unknown build ID.

WebAssembly loaded by a browser stays on explicit rules under RISK-INDIRECT-INPUTS. Hosts that are killed before they write a profile belong to rpl-ybj4e8.
