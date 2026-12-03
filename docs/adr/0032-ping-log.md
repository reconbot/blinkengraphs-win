# `blinkengraphs ping` logs every reply and hop in one record format

`ping` keeps the last 24 h in memory (`--memory`) and writes nothing to disk unless asked. `--log PATH` appends each record as a line of JSON Lines or CSV. The format comes from `--log-format`, else from the extension (`.csv`, or `.jsonl`, `.ndjson`, `.json`). When `PATH` already exists, its records for this run's targets within the memory window are replayed into the graphs first. When stdout isn't a console, it gets the same records, as JSONL unless `--log-format` says otherwise. `--plain` keeps the human lines and the final report.

## Records

Every record has `type`, `at` (UTC, RFC 3339 with milliseconds) and `target`. `target` is a normalized URL: the scheme is always given, the host is lowercased, the port is always given except for `icmp`, and `http` has a path. Examples: `icmp://gateway`, `tcp://example.com:443`, `dns://1.1.1.1:53`, `https://example.com:443/`.

- `unresolved`: the target had no address, so nothing was sent; `reason` says why. It is written every round the target fails, and it is retried each round.
- `reply`: something was sent. Adds:
  - `kind`;
  - `target_ip` (always set) and `target_rdns`;
  - `result`, which is `answered`, `timeout` or `denied`;
  - `rtt_ms`, set whenever something answered;
  - `trace_id`, when a path was traced alongside.

  Each kind adds its own fields:
  - `icmp`: `responder_ip`, `reply_ttl`, `status`.
  - `tcp`: `port`, `status` (`open` or `closed`).
  - `dns`: `port`, `query`, `qtype`, `rcode`, `answers`, `truncated`.
  - `http`: `port`, `status`, `http_version` and `timing`, which holds `dns_ms`, `connect_ms`, `tls_ms`, `request_sent_ms` and `first_byte_ms`. `tls` holds the version and cipher, where known.
  - `trace`: one record per TTL. It has `trace_id` (a UUIDv7 shared by the path's hops and its target's reply), `ttl`, `responder_ip`, `responder_rdns`, `reply_ttl` and `status`. The hop that reached the target is the one whose `responder_ip` equals `target_ip`.

JSONL writes the fields of the record's type and kind, with `null` where nothing is known. CSV has one column per field of every type: `timing` becomes `timing_dns_ms` and so on, and `tls` becomes `tls_version` and `tls_cipher`. A record leaves the other columns empty. The reader finds columns by their header, so columns added later don't break older logs.

## Choices

- Hops are separate records grouped by `trace_id`, rather than an array inside the reply. Every record stays flat, so CSV holds it without nesting.
- A trace stops at the TTL that reached the target. TTLs past the last one that answered are left out, as the hop table leaves them out. A path that filters ICMP would otherwise write 30 empty hops every round.
- Run and round numbers were left out. `at` orders records, and `trace_id` joins a reply to its path.
- The detail fields that the probes don't measure yet are written as `null`: ICMP status and reply TTL, TCP open or closed, DNS rcode, and HTTP status, version and timing. They are filled in as the probes learn to measure them.
- An unresolvable target is now shown as unresolved, not as 100% loss: nothing was sent, so there was nothing to lose.
