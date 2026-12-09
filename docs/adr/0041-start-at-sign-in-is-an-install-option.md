# Starting at sign-in is an install option, switched in Windows Settings

The MSI wrote a `Run` value on every install (ADR 0010), and nothing turned it off but deleting it. Now:

- **The installer asks.** A Startup page after the scope choice has "Start blinkengraphs at sign-in", checked by default. Silent installs take `AUTOSTART=0` to skip the `Run` value. An upgrade that doesn't pass `AUTOSTART` keeps the old install's choice: on if a `Run` value was there.
- **Windows Settings switches it afterwards.** The app's Settings has no toggle of its own. Its Startup group opens Windows Settings → Apps → Startup (`ms-settings:startupapps`), the switch users already know, which Task Manager's Startup tab shares ([Microsoft Support](https://support.microsoft.com/en-us/help/4558286)). Windows keeps that switch in `Explorer\StartupApproved\Run` by the value's name, apart from the `Run` value itself. So the name `blinkengraphs` must stay the same, and an upgrade that rewrites the value leaves the switch as the user set it.
- **The value passes `--at-sign-in`.** It lets the tray tell a sign-in launch, which waits the Wake Delay before measuring (ADR 0019), from a launch by hand, which measures at once.

## Considered options

- **A toggle in the app's Settings that writes the `Run` value.** Rejected: an Everyone install's value is in HKLM, which a standard user can't change. Windows would also show two switches that could disagree.
- **The tray checks a config setting and exits at sign-in when it is off.** Rejected: it adds a second switch, and Windows would still list the app as enabled.

## Open

For an Everyone install, Windows keeps the switch under HKLM (`StartupApproved\Run`). So a standard user can probably not switch it off without admin. This is unverified. Admins choose with `AUTOSTART` at install.
