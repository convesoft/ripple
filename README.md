# Ripple

Ripple will run only the tests a change affects in Rust workspaces that use [cargo-nextest](https://nexte.st). It will replace cargo-affected in convesoft projects.

The Rust library defines shared types for source items, tests, and build artifacts. `cargo ripple capabilities --json` reports the running build and what it supports. `cargo ripple collect --full` runs the suite with coverage and stores what each test ran as the baseline. `cargo ripple collect --diff` refreshes the affected tests of that baseline and keeps the coverage of the others. [Collect coverage only on request](docs/collection.mara.md) says when a refresh pays off. `cargo ripple status` inspects a baseline and explains why it does not fit the current build. `cargo ripple select --json` lists the tests that the changes since the last collection affect, or asks for the full suite. `cargo ripple run` runs those tests, or the full suite, without coverage. The `cargo-ripple` crate on crates.io is still a placeholder.

If a test finds a file by its place beside a built program, such as `target/tool-1.0/tool` from `target/debug/app`, declare the file under `runtime` in `[workspace.metadata.ripple]`. A collection then links it to the same place beside its own programs. It refuses to start the tests if the build writes something there itself. [ADR-RUNTIME-LINKS](docs/collection.mara.md) has the details.

Ripple compares a `runtime` file, so any change to it leads to the full suite. If your workspace builds the file from the code under test, as Mara builds its Node addon `target/debug/libmara_node.so`, declare it under `built` instead. Ripple then links the file but does not compare it, so a change that shows only in the file selects no test. Add a path rule that selects the tests of the file when its sources change, as Mara's rule selects the host tests for the sources of the addon. [ADR-BUILT-FILES](docs/collection.mara.md) shows both.

If a crate compiles a file in, for example with `include_str!`, or a build script reads it, a path rule only adds its tests to what the change selects anyway. Only rules with the filterset `none()` silence such a file, and `cargo ripple select` then lists it as `silenced`. In a path pattern `*` also matches `/`, so `*.md` covers every directory. [REQ-INPUT-RULES](docs/selection.mara.md) has the details.

[`@convesoft/ripple`](packages/ripple/README.md) gives Node programs the same reports. It is not on npm yet.

- [docs/index.mara.md](docs/index.mara.md) is the entry to the documentation, kept with [Mara](https://github.com/convesoft/mara).
- [AGENTS.md](AGENTS.md) holds the commands and the rules for contributors and coding agents.

## Develop

Ripple needs the Rust toolchain that `rust-toolchain.toml` pins, cargo-nextest, Node and pnpm.

```sh
pnpm install --frozen-lockfile
pnpm run checks
```

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option.
