# A send the OS refuses is `denied`, not loss

With a Tailscale exit node on, Tailscale's WFP rules refuse traffic from the other adapters, so every Probe pinned to Wi-Fi failed. The app counted those as 100% loss on the Wi-Fi line, though nothing left the machine. The spec already has a result for this: `denied`, which records nothing and keeps the Probe out of the Verdict (spec `rules/probe-stats.md`).

## What counts as denied

linkcheck showed the refusal arrives at once as an error, not a timeout (research 08 §5):
- ICMP: `IcmpSendEcho2Ex` or `Icmp6SendEcho2` fails with `IP_GENERAL_FAILURE` (11050), or a reply carries it as its status.
- TCP, UDP and DNS: the connect or send fails with `WSAEACCES` (10013), which Rust reports as `PermissionDenied`.

A timeout stays a loss. `IP_GENERAL_FAILURE` is generic and could have other causes. They are still sends that never went out, so `denied` stays true to what happened.

## How it shows

- `Transport` returns `Sent::{Reply, Lost, Denied}`, and a Round carries its denied Probes apart from its results.
- History keeps, in memory only, when each (Link, Probe) was last refused. A result sent after that clears it. While a Probe is denied within the recent window, it has no stats, so the Verdict leaves it out. It still has a Panel line, which reads "not sent". So does every other readout of it, the Strip and tooltip included: they all ask `meters::reading` (blinkengraphs-rs ADR 0005), and none shows a loss for a Probe that measured nothing.
- `blinkengraphs status` prints "not sent: refused by a firewall", and `status --json` sets `denied`.
- `blinkengraphs ping` reports the same text as the reply's error and counts no loss.
- A Hop Trace TTL that couldn't be sent records no hop.
