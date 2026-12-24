# Ripple

Ripple runs only the tests a change affects, for Rust workspaces tested with [cargo-nextest](https://nexte.st). It succeeds cargo-affected for the projects of convesoft. Nothing is implemented yet: the crate `cargo-ripple` on crates.io is a placeholder.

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
