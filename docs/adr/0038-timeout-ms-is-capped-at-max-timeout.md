# A Probe's `timeout_ms` is capped at `max_timeout_ms`

Spec `rules/probe.md` defaults `timeout_ms` to `min(interval_ms, max_timeout_ms)` but lets a URL set a longer one, and `rules/history.md` gives each Probe its own grace, `⌈timeout_ms / 1000⌉ + 1` s.

History here keeps one grace for every key, from `max_timeout_ms` (`history::archive::grace_s`): an Archive Row closes once the slowest result can no longer arrive, and a per-key grace would hold every Row open for the slowest Probe or need a close time per key. So `Row::timeout` caps an explicit `timeout_ms` at `max_timeout_ms` too. A longer timeout is accepted in config.toml and runs at the cap.

This is a departure for this app's normal use (spec ADR 0002). It replaces the per-Probe grace in `rules/history.md` and an explicit `timeout_ms` above `max_timeout_ms` in `rules/probe.md`. No vector is voided: none sets a `timeout_ms` above `max_timeout_ms`.
