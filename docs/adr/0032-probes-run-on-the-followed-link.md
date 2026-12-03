# Probes run on the followed Link alone

ADR 0020 ran every Probe Group once per Link, as spec 5.0.0 asks. On a machine with Ethernet, Wi-Fi and a VPN up, that sent every Target three times and drew three lines per Probe, while the Adapter setting, which reads as choosing the network to measure, chose only which of them the Verdict judged. The owner found this confusing and asked for one measured Link.

So the Prober sends each Probe Group once, on the followed Link: the pinned adapter's, else the one carrying the default route (`engine::groups_on`). When the followed Link changes, the Probe Groups move to it.

This is a departure for this app's normal use (spec ADR 0002). It replaces:

- spec `CONTEXT.md`, Link: "Several Links can be active at once …; each is measured on its own".
- spec `rules/probe-stats.md`: "a Probe on each active Link has its own" stats. Only the followed Link's Probes have stats.
- spec `rules/verdict.md`, `via_vpn`: "the Gateway Probes are those of the Link carrying the tunnel". The carrying Link is no longer probed, so under a VPN the Verdict has no Gateway Probes and says the gateway was not measured.

No vector is voided: the vectors test the rules on given results, not which Links are probed.

## Unchanged from ADR 0020

- A Link's identity, the pinned sends, the route check and the Link settle.
- Throughput is still read for every Link's adapter.
- History keys name the Link, so a Probe keeps separate History on each Link it was followed on, and the Panel's Link picker draws them.

## Consequences

- A fault on a Link that is up but not followed goes unseen until that Link is followed.
- `engine::verdict_probes` still reads the carrying Link's Gateway Probes, and finds none.

## Open

How to tell a LAN fault from a tunnel fault while a VPN is followed: probe the carrying Link's Gateway alone, or something else. Research first (07, 08), then a later PR.
