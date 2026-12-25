---
title: A usual collection misses that a declared file is absent beside its programs
status: todo
type: bug
priority: high
discovered_from: rpl-hpkbb3
created_at: 2026-12-25T19:35:49Z
---

Without `--build-dir`, a collection records a declared file such as `target/tool-1.0/tool` from the ordinary target directory. Its programs lie in `target/ripple/build-<hash>/target/debug` and find no such file beside them. A program that takes another path without the file gets coverage of that path, and the baseline still fits later requests. `main` at 441ab7c does this too.

Reproduction: declare `runtime = ["target/tool-1.0/tool"]` and create that file. The program calls `second` if `../tool-1.0/tool` exists from its directory, and `first` otherwise. A test starts the program.

1. `cargo ripple collect --full` succeeds.
2. Break `second`.
3. `cargo ripple select` answers with an empty selection, but `cargo nextest run` fails.

With `--build-dir`, a collection compares both files, as ADR-BUILD-DIRECTORY describes. The same rule for the usual directory would make every baseline with a declared file in the target directory unusable, even if the tests read that file by its path. So this needs a decision.

- [ ] Decide how a usual collection treats a declared file of the target directory.
- [ ] Prove it with the reproduction.
