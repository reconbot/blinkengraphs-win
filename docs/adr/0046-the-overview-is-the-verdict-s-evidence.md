# The Overview is the Verdict's evidence

The Overview drew System's and Network's cards at half size: four system graphs and Latency. The taskbar Meters already give that glance, so the Overview repeated them and explained nothing the tabs behind it didn't. It now shows, under the Verdict:

1. **One row of tiles, one per Section:** a name, the reading in the Meter's warning colors, and a sparkline. Task Manager's Performance list does the same, with the full graph one click away ([Windows Central](https://www.windowscentral.com/whats-new-task-manager-windows-11-version-22h2)). The latency tile reads the Probe on the Latency Meter, as the Mac's does, so it matches the taskbar.
2. **The path:** This PC, the Gateway, the ISP, and the target, each with its latency and loss. Each segment takes the color of the stop it reaches, so where loss starts shows where the fault is, as PingPlotter's trace graph reads ([PingPlotter](https://www.pingplotter.com/fix-your-network/getting-started/the-trace-graph.html)). The ISP stop is the first hop with a public or CGNAT address. Its loss counts only when the target loses too, because a router may rate-limit replies to traces ([RFC 4443 §2.4(f)](https://www.rfc-editor.org/rfc/rfc4443#section-2.4)). `engine::path` picks its Probes from the Diagnostics members the Verdict reads ([rs ADR 0004](https://github.com/reconbot/blinkengraphs-rs/blob/main/docs/adr/0004-the-path-picks-its-own-inputs.md)), so there is no path with Diagnostics off.
3. **The latency graph,** unchanged: latency over time is the network's story.
4. **The three busiest processes by Impact,** only while CPU, memory or disk is past the Meter's warning level. iStat Menus lists top apps the same way ([MacRumors](https://www.macrumors.com/2024/07/31/istat-menus-7-0-brings-new-features)). The Process Snapshot already runs while the Panel is open (ADR 0003).
5. **Recent events:** the newest Episodes (spec `rules/episodes.md`), each with its worst headline, when it ended and how long it lasted, so a fault that cleared before the Panel opened still shows. Episodes are saved beside Raw in the History database and kept as long as A3 keeps a day.
6. **The connection:** the followed Link's adapter, its addresses, and the Public Address.

Each block opens System or Network. Apart from Episodes, every value is one the Panel already shows elsewhere.

## Considered options

- **Keep the cards, add the path.** Rejected: the Panel would grow past most screens, and the system graphs would still repeat System.
- **A Windows-only log of Findings.** Rejected: the other apps should list the same events, so Episodes became a spec rule first.
