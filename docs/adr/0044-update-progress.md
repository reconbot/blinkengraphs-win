# Settings → Updates shows one progress bar and every step, after Windows' own guidance

[ADR 0050](0050-updates-are-offered-on-the-overview.md) moves the offer to the Overview too, with its change log, and fixes the space each step takes.

Before this, an update showed a line of small grey text that changed in place, and nothing while the MSI downloaded. The owner asked for a progress bar and a flow that follows published UX guidance. `update::Step` names each state; the Panel draws it.

- **Offer:** an InfoBar-style box with the version, the download size, one accent button, Update and restart, and Release notes ([InfoBar](https://learn.microsoft.com/windows/apps/design/controls/infobar)). The button says the app restarts, since Windows Installer closes the tray.
- **Checking:** an indeterminate bar, since GitHub's answer has no known end ([progress controls](https://learn.microsoft.com/windows/apps/design/controls/progress-controls)).
- **Downloading, verifying, installing:** one determinate bar that runs once to the end: the download fills 90 %, the SHA-256, signature and version checks the rest, and handing the MSI to Windows Installer fills it ([Win32 progress bars](https://learn.microsoft.com/windows/win32/uxguide/progress-bars): "don't restart progress"). The label starts with a verb, ends with an ellipsis, and counts megabytes, not percent, which the bar already shows. `msiexec /passive` then shows its own progress.
- **Cancel** while checking and downloading, labelled Cancel rather than Stop because nothing is written to disk until the download is whole. It takes effect at once (ADR 0054).
- **Failed:** an error InfoBar that names the stage in its title (Couldn't check for updates, Couldn't update), gives the reason, and offers Try again, which repeats that stage, and Release notes.
- **Nothing newer:** "You're up to date.", as Windows Update says it.

`blinkengraphs update` prints the megabytes downloaded on one line when stdout is a console.

## Considered options

- **A percentage on or beside the bar.** Rejected: the Win32 guidance says the bar conveys it.
- **A bar per step.** Rejected: a bar that restarts says nothing about when the whole will finish.
- **A toast with a progress bar** ([toast progress bar](https://learn.microsoft.com/windows/apps/develop/notifications/app-notifications/toast-progress-bar)). Rejected for now: it needs app notification registration, and the user clicked inside the Panel, so the Panel is where they look.
