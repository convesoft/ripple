---
title: Request validation differs from nextest in three spellings
status: todo
type: task
priority: deferred
tags:
  - deferred
discovered_from: rpl-3qapr0
created_at: 2026-12-25T13:04:42Z
---

Ripple checks the options after `--` before it reads a workspace ([ADR-COLLECT-REPORT](../docs/interface.mara.md)). A review of `cargo ripple collect --full` found three spellings that it treats differently from `cargo nextest run`. Start in `crates/cargo-ripple/src/nextest/options.rs` and compare each with the pinned nextest.

- [ ] `--message-format` given more than once.
- [ ] `--jobs` together with `--test-threads`.
- [ ] `--config-file -`, where `-` is the name of a file.
