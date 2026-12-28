# An administrator turns updates off with a policy value, which the installer can write

Since [ADR 0055](0055-the-command-line-is-its-own-program.md) this concerns the app alone: the command line has no updates and no settings.

The owner asked for managed installations to turn auto-update (ADR 0028) off, for the command line and the tray alike. A fleet's IT deploys each release itself, and a user must not undo that.

## The switch

`DisableUpdates`, a non-zero DWORD under `SOFTWARE\Policies\blinkengraphs`, in HKLM or HKCU. The Policies key is where Windows keeps settings an administrator owns: Group Policy and Intune write it, and a standard user can't change either hive's copy. Both processes read it once at start (`update::managed`), so a change applies when the tray or the command restarts.

While it is set:
- The tray never asks GitHub, and the Panel shows no update banner.
- The command line prints no update notice, and `blinkengraphs update` (with or without `--check`) exits 1 naming the policy.
- Settings → Updates is greyed with "Turned off by your organization's policy", and `blinkengraphs set` refuses any `updates` key, through the tray or not. Other settings are untouched.

Turning everything off, not only the install, means a managed machine makes no request to GitHub at all.

## The installer

`msiexec /i … ALLUSERS=1 UPDATES=0` writes the HKLM value. The installer's own dialogs don't offer it: managed fleets install silently.

- **Per-user installs refuse it:** HKCU's Policies key is read-only to its user, and a per-user install isn't a managed one. An administrator can still set the HKCU value by user policy.
- **Upgrades keep it:** a major upgrade removes the old product, and with it the value. So the installer reads the value first and sets `UPDATES=0` itself unless the command line passes `UPDATES`. Deploying a new release needs no new arguments.
- **Uninstall removes it**, as it removes everything else the MSI wrote. A value Group Policy also sets returns at the next policy refresh.

CI checks each of these in `installer.yml`.
