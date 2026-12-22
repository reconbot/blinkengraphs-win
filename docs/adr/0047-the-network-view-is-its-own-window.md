# The Network View is its own window

Superseded by [ADR 0048](0048-the-panel-is-the-only-window.md): the window is gone.

The iOS app is a network tool only, and the owner wanted the same tool on the desktop: a window to sit in while diagnosing, not the Panel, which closes when it loses focus. Spec 13.3.0 names it the Network View and lays it out (`rules/network-view.md`); this app follows that layout.

- **A normal window**, from the tray menu's Network item or the Panel's Network tab. It has a title bar and a taskbar button, can be resized, and stays open until closed. It shows the network only: CPU, memory and disk stay in the Panel.
- **The Panel's cards, reused.** `NetworkView` holds its own `Panel` state for the range, the picked Link and Compare networks, and draws the latency graph, Public Address and Hop Traces with the Panel's code, so the two never disagree.
- **Networks lists the Links with History in the range.** Probes run on the followed Link alone (ADR 0034), so only that Link has a Verdict now; the others say they were measured before. Picking one graphs it; Compare networks draws one line per Link and Probe.
- **Probe cards** show every scheduled network Probe on the followed Link, with its URL, since two Probes can share a name.
- **The report** is copied as text, as on iOS. Redacted, a public IPv4 address keeps three octets, an IPv6 one two groups, and hop names are dropped.
- **The software renderer** (no OpenGL 2) draws one window only, so there the Network item opens the Panel's Network tab instead.
