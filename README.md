# Ripple

Ripple will run only the tests a change affects in Rust workspaces that use [cargo-nextest](https://nexte.st). It will replace cargo-affected in convesoft projects.

The Rust library defines shared types for source items, tests, and build artifacts. The command and the `cargo-ripple` crate on crates.io are still placeholders.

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
