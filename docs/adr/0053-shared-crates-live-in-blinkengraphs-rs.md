# The shared crates live in blinkengraphs-rs

**Status:** accepted

A Linux command line needs this app's rules, History, engine and `probe`. The owner chose a repository for Linux and another for the crates both use, so 15 crates moved to [blinkengraphs-rs](https://github.com/reconbot/blinkengraphs-rs) with their history, and [blinkengraphs-linux](https://github.com/reconbot/blinkengraphs-linux) holds the Linux program. This replaces the layout in `docs/PLAN.md`.

- **What moved:** `collect`, `config`, `engine`, `fixtures`, `history`, `ipc`, `meters`, `model`, `palette`, `probe`, `records`, `render`, `verdict` and the spec's conformance tests, with two new crates: `cli`, the commands both programs have, and `netdev`, Linux's interfaces.
- **What stayed:** the tray, `panel`, `softpanel`, `update`, the installer and the screenshots. `linkcheck` and the Windows-only commands stayed too, until [ADR 0055](0055-the-command-line-is-its-own-program.md).
- **One pin.** Every shared crate comes from one commit of blinkengraphs-rs, a release tag once it has one. This repo's `spec` submodule, which only the icon needs, must be the one that commit pins; CI compares them.
- **This app names its version and overrides at build time**, in `.cargo/config.toml` ([blinkengraphs-rs ADR 0002](https://github.com/reconbot/blinkengraphs-rs/blob/main/docs/adr/0002-an-app-names-its-version-and-defaults-at-build-time.md)). The release workflow's `BLINKENGRAPHS_VERSION` still wins.
- **Earlier ADRs and research stay here**, where they were decided. Comments in the shared crates cite them as `win ADR 0019`; paths such as `crates/probe` in them now mean blinkengraphs-rs.

## Consequences

- A change to a shared crate takes two steps: a pull request and release in blinkengraphs-rs, then one here that moves the pin.
- The spec's vectors run in blinkengraphs-rs, not here.
