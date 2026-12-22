# The Panel is the only window

The Network View's window ([ADR 0047](0047-the-network-view-is-its-own-window.md)) missed the mark for the owner. The Panel's Network tab had grown the same latency graph, Hop Traces and Public Address, so the window mostly repeated it. The window, the Network tab's button and the tray menu's Network item are removed.

- **To sit in while diagnosing:** the Panel's pin keeps it open when another window takes focus.
- **Gone with the window:** the copied network report, plain or redacted; a sparkline card per Probe; the Networks list with each Link's Verdict; and Compare networks. The Network tab still graphs one Link at a time from its Link menu.
- **The spec's Network View** (`rules/network-view.md`) is the iOS app's screen; this app doesn't draw it.
