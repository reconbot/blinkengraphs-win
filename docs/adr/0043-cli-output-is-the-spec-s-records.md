# The command line writes the spec's records

Spec 13 defines one shape for what a platform writes for scripts ([`rules/records.md`](https://github.com/reconbot/blinkengraphs/blob/main/rules/records.md), spec ADR 0008); spec 13.1 lets a Result carry milliseconds and a fractional `rtt_ms` when it was timed finer. The `records` crate writes them and passes `vectors/records`. It supersedes [ADR 0032](0032-ping-log.md)'s record format; its choices about when the log is written and replayed still hold.

- `probe --log`, and `probe` piped: one Result per target per round, timed in milliseconds, or one Skipped when nothing was sent (`unresolved`, `denied`). A traced path is `details.hops` in that Result, not records joined by `trace_id`. A router's unreachable is a failure whose `reason` and `icmp_status` name it; a TCP reset is a success with `state` `closed`, as spec `rules/probe.md` has it.
- Windows adds to `details`: the target's `address` and `rdns`; `responder` beside `icmp_status`; DNS's `query`, `qtype`, `answers` and `truncated`; `timings.request_sent`; and each hop's `rdns`, `reply_ttl` and `icmp_status`.
- Replay reads only records. Lines from before 8.0 are counted and skipped, with one line on stderr. A CSV log from before 8.0 gets the new header before the first new line, so it stays readable from there on (owner's decision).
- `export`: Export Rows. A Link's `interface` is its adapter's alias while the adapter exists, else its NET_LUID as 16 hex digits.
- `status --json` and `watch --json`: the Status as before, with the Verdict record's keys: `record`, `at` in RFC 3339, and findings with `rule`, `Ok`/`Warn`/`Crit` and the spec's Fault Domain names (owner's decision).

## Considered options

- **Keep ADR 0032's format for the probe log.** Rejected: a script would read the probe log one way here and another way on every other platform.
- **Replay both formats.** Rejected: two readers to keep for a log that holds 24 h by default.
- **Print only the Verdict record from `status --json`.** Rejected: scripts reading Sections, Links or Public Addresses would lose them.
