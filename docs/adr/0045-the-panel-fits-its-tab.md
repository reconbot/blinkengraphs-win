# The Panel is no taller than its tab, and its cards say they open

The Panel opened at 780 points, or the height the user dragged it to, on every tab. The Overview needs about 740, so most screens showed it ending in empty space, and the cards gave no sign they open System or Network until the pointer happened to change.

- **The height is capped by the tab's content.** The Panel measures the open tab's whole height each frame (header, scrolled content, margins) and the window is the smaller of that and the default or dragged height. It follows the content while open: a tab switch, a new Finding, the rule walk unfolding. The edge nearest the taskbar stays put, so it grows and shrinks away from the taskbar, as Windows' own flyouts do.
- **A drag stops the fitting until the Panel closes.** Dragging an edge makes the user's height the cap, saved as before; Settings → Reset returns to the default. Fitting during a drag would fight the user's pointer.
- **A card that opens details looks clickable.** It ends its title row in a chevron, as a clickable WinUI SettingsCard does ([Microsoft Learn](https://learn.microsoft.com/en-us/dotnet/communitytoolkit/windows/settingscontrols/settingscard)). On hover it lightens and takes its Section's color at the edge, besides the hand cursor. The card is still read from the pointer rather than a widget, so the graphs keep their hover readouts.
- **A card's title gives way to its value.** The title truncates before it runs under the value. Throughput's two rates go on their own row, since a Link's name and two rates don't fit half the Panel's width.

## Considered options

- **Fit only at open.** Rejected: switching from Overview to Network would then scroll a short window, and a Finding arriving would push the Latency card out of view.
- **Lower the default to the Overview's height.** Rejected: the Overview's height changes with the Metrics picked, the Findings and the text size.
