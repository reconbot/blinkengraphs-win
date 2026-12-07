# Failed HTTPS results stay beside Raw

Spec 9.0.0 adds `failed`: an HTTPS Probe whose TLS handshake or certificate check failed. It is its own share in the Probe stats, not a loss (`rules/probe-stats.md`). The spec doesn't say how a failed result enters Raw, the Archives or a graph; `rules/history.md` knows only replies and losses.

Raw keeps one `rtt_ms` per result, where none is a loss. Writing a failure there would draw it as a loss mark and count it in every Archive Row's loss. So a failure is kept beside Raw instead, as `denied` is:

- History keeps each (Link, Probe)'s failure times in memory and ages them out with Raw. They are not written to disk, so the share starts again at zero after a restart.
- Probe stats count them in the window, so `loss` and `failed` follow the spec and its vectors.
- Graphs and Archive Rows never see them: a Probe that only fails draws no line. Its legend entry reads `TLS failed {share}%`, and a hover says it is not a loss.

No vector is voided. If the spec later defines failed results in the Archive, this gives way to it.
