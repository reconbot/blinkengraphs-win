# The command line is its own program

**Status:** accepted. Supersedes [ADR 0024](0024-command-line-and-tray.md).

[Spec ADR 0019](https://github.com/reconbot/blinkengraphs/blob/main/docs/adr/0019-the-command-line-stands-alone.md) makes `blinkengraphs` one utility for Windows, macOS and Linux that never talks to an app. Here, `cli/src/main.rs` only calls blinkengraphs-rs's `cli::run`.

- **The pipe is gone** from the tray, and with it the check that both programs are one release. Each runs beside any version of the other.
- **`start`, `restart`, `quit`, `status`, `watch`, `get`, `set`, `export`, `series`, `update` and `linkcheck` are gone.** The Panel and the tray menu do what is left of them: Settings, Export all, updates, Quit.
- **The installer still ships it**, on the PATH as `blinkengraphs` and `blinken`, built and signed here with the app. It is still the installer's `blinkengraphs.exe`, so an upgrade replaces the old one in place.
- **Each release also has it alone**, in `blinkengraphs-cli-<version>-<arch>.zip`. It comes from here rather than blinkengraphs-linux because this repo holds the Windows signing.
- **`[cli.probe]` in config.toml does nothing.** The file keeps it, so an older version still reads it.

## Consequences

- A script that ran `blinkengraphs status --json` moves to `blinkengraphs check --json`, whose record is the spec's `check`, about the network only.
- Deployment tools can no longer change settings with `set`. The update policy ([ADR 0029](0029-managed-updates.md)) still works.
