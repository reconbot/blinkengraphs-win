# blinkengraphs

Project memory lives in the repo: decisions `docs/adr/`, plan `docs/PLAN.md`, research `docs/research/`. Record learnings there.

The rules, History, the engine, the Probe sockets, the counters and the commands Linux shares are reconbot/blinkengraphs-rs; `Cargo.toml` pins one commit or tag of it for every crate (ADR 0053). A change to those is a PR there first, then a PR here that moves the pin. This repo holds the tray, the Panel, the installer, updates, `linkcheck` and the Windows-only commands. To try an unreleased change to a shared crate, add `[patch."https://github.com/reconbot/blinkengraphs-rs"]` with a path for each changed crate to `Cargo.toml`, uncommitted.

The spec repo, reconbot/blinkengraphs, authors the vocabulary, rules, vectors, fixtures, tokens, defaults and icon. blinkengraphs-rs implements it and runs its vectors; `spec/` here is a submodule for the icon, on the commit blinkengraphs-rs pins (`.github/scripts/spec_matches.sh` checks). Bump both pins in one PR (spec `docs/sync.md`). A rule this app needs starts as a spec PR, unless it is a departure for this app's normal use ([spec ADR 0002](https://github.com/reconbot/blinkengraphs/blob/main/docs/adr/0002-platforms-may-depart-for-their-normal-use.md)): then it is an ADR here naming the rule it replaces.

Defaults: the shared `config` crate merges `defaults.override.json`, named in `.cargo/config.toml`, over the spec's `defaults.json` (spec `rules/defaults.md`). Override a default there, with the reason in an ADR.

Skills (`mattpocock-skills`): `domain-modeling` when a term or decision changes, `codebase-design` when shaping a module interface, `tdd` for features and fixes, `writing-for-agents` for any doc or CLAUDE.md edit.

Comments carry only what code can't: the why, the Win32 gotcha, the source URL. Prose earns each sentence.

Commits follow Conventional Commits; release-please builds the changelog from them.

Commits, PRs and comments stay free of session links and personal or employer details; the repo is public.

Never force-push `main` once the repo has a release.

A PR that changes what the app draws gets the `screenshots` label; CI renders a PR only then (ADR 0051). Batch commits into one push: each push builds.

Release PRs (release-please) merge only after the owner has reviewed them and said so. Feature PRs merge when tests pass.
