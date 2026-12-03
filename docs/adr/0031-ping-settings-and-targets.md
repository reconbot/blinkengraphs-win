# `blinkengraphs ping` takes settings, URI targets and reverse DNS names

`ping` is a standalone tool: it reads config.toml but never writes it, and it records nothing to disk.

## Settings

`[cli.ping]` in config.toml sets `targets`, `interval`, `window`, `view`, `memory`, `log` and `log-format`. Each layer overrides the one before: built-in defaults, then `[cli.ping]`, then the command line. Targets named on the command line replace the settings' list; with neither, the enabled Probe Groups' Targets are used. Settings are parsed as the flags they stand for, so a bad value is reported the same way, prefixed with `[cli.ping] in config.toml`. Durations take `ms`, `s`, `m` or `h`, and a bare number is seconds.

The tray reads and rewrites config.toml. It keeps `[cli]` as read and writes nothing when it is unset, so a user's file only gains the table if they add it.

## Targets

A target picks its own Kind, so one run can mix them:
- `icmp://host`, `tcp://host:port`, `dns://host`.
- `http://` and `https://` URLs: a full request, TLS included. On Windows it is a WinHTTP `HEAD` in a new session, so no connection is reused. It is timed from connect to the response headers. Any HTTP status counts as a reply, since the server answered.
- A bare host or `gateway` uses `--tcp` or `--dns`, else ICMP.

`gateway` is looked up every round, so it follows a change of network. Targets added in the TUI follow the same rules. A bad one is shown in the footer and kept in the input for fixing.

## Names

Each round resolves a host name again, so a changed address is followed. Target and hop addresses show their reverse DNS name once the lookup returns, and `--json` adds `rdns`. Every 10 s the Links are listed, as the tray does. When they change, the reverse DNS cache is dropped, because a new network's resolver can answer differently. Lookups already running on the old network don't refill it.
