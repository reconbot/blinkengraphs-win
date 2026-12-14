# blinkengraphs vocabulary

The glossary is shared by every platform and lives in the spec repo: [reconbot/blinkengraphs `CONTEXT.md`](https://github.com/reconbot/blinkengraphs/blob/main/CONTEXT.md). Change terms there. This glossary holds only what the spec leaves to each platform.

## Surfaces

**Tray Icons**:
The Surface where each Meter is its own notification-area icon.
_Avoid_: systray, menu-bar item

**Taskbar Strip**:
The Surface where all Meters sit side by side, docked inside the taskbar. When it is active, a single Menu Icon stays in the tray.
_Avoid_: deskband, toolbar, overlay

**Menu Icon**:
The single Tray Icon kept while the Taskbar Strip is attached. It carries the right-click menu and opens the Panel. It shows the app icon (default), the app icon colored by the Verdict, or one Section's Meter.
_Avoid_: tray button
