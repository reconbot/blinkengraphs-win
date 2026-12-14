# `blinkengraphs probe` replaces `ping`

Its log bullets are superseded by [ADR 0043](0043-cli-output-is-the-spec-s-records.md): a failure is `status` `failure` with its `reason`, and `probe` is the canonical URL.

Spec 10.0.0 writes every Probe as a URL, so the command line takes the same URLs the Probe Groups hold. `blinkengraphs probe [URL ...]` replaces `blinkengraphs ping`, with no alias: an alias would keep the old Target syntax alive beside the URL one. It supersedes the Targets and Settings sections of [ADR 0031](0031-ping-settings-and-targets.md); ADRs 0032 and 0033 carry over with `probe` for `ping`.

- An argument is a spec Probe URL. A bare host or `gateway` is `icmp://`. `--tcp` and `--dns` are gone, since `tcp://host:port` and `dns://host` say it.
- `trace://host` runs ICMP with the hop list; `trace://host?proto=tcp` runs TCP to the port it names.
- Local and `public://` Probes are refused: they have no round trip to graph. So is `via`: the command runs on the default route.
- A failed TLS handshake is a failure, logged with `result` `failed` and a `reason`, not a timeout (spec `rules/probe-stats.md`).
- Settings move from `[cli.ping]` to `[cli.probe]`, with `probes` for `targets`. The config reset ([ADR 0037](0037-settings-and-history-start-over-at-spec-10.md)) drops the old table.
- Log records name `target` by the canonical Probe URL (`dns://1.1.1.1`, `https://example.com/`), not ADR 0032's port-always form. An http query string is kept as typed.
