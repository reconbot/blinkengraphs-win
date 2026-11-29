# The command line starts the tray and talks to it over a pipe

The owner wants `blinkengraphs status` in a terminal. A GUI-subsystem exe can't serve that: the shell doesn't wait for it, so its output lands after the prompt. So the app is two programs in one folder, as Tailscale ships `tailscale.exe` beside its GUI:

- **`blinkengraphs.exe`**, a console program: `status`, `watch`, `--json`, `linkcheck`, `version`, `quit`. With no command it starts the tray.
- **`blinkengraphs-tray.exe`**, today's app. It measures, owns History and draws the Strip and Panel. The Run key and the Start menu shortcut start it.
- Later, the companion service for the Elevated Extras (ADR 0008, ADR 0025).

The installer puts the folder on the user's PATH for Just me and on the machine's for Everyone. The portable download is a zip, since the two programs must stay side by side.

## The pipe

The tray serves `\\.\pipe\blinkengraphs-<user SID>-<session>` (`crates/ipc`). The user and session are in the name because pipe names are machine-wide, while the tray runs once per session. The checks follow Tailscale's `safesocket/pipe_windows.go` (research 08):

- **The tray** creates the first instance with `FILE_FLAG_FIRST_PIPE_INSTANCE`, so it fails, rather than joins, if another process holds the name. The pipe is owned by the user and grants access only to that user, which includes the right to create instances. It rejects remote clients. The next instance always exists before the current one is handed off, so the name is never free.
- **The command line** refuses a pipe that another user owns or that grants anyone else access: either would let another user be the one answering. It also checks that the server's PID is the one its Hello names.

`status` asks the tray rather than reading `history.db`: the tray's Raw is up to 5 s newer than the file, and only one program then reads the History format.

## Versions

Each side's first line is a Hello: role, the protocols it speaks (oldest and newest), its release, its commit, its PID. The protocol is a number bumped only for a change the older side can't ignore. New optional fields don't bump it, and unknown fields are ignored. The Hello and the `quit` request are frozen, so any two versions can identify each other and the newer one can ask the older to quit.

On meeting the tray (`ipc::meet`):
- **Same release:** go on.
- **The command line is newer and the tray is its sibling** (same folder): it asks the tray to quit, waits for it to exit, and starts the new one. This covers an update that didn't restart the tray.
- **Otherwise, with a protocol in common:** go on, after a one-line warning, as Tailscale's CLI does.
- **No protocol in common:** say which side to update. A tray outside this folder, or a newer one, is never restarted.

## Upgrading from 4.2

4.2's `blinkengraphs.exe` was the tray, registered with `RegisterApplicationRestart` to relaunch itself after an installer closes it. After the upgrade that path is the command line, which starts the tray when run without a command. A 4.2 tray has its session window but no pipe; the command line closes one from its own folder the way Restart Manager does (`WM_ENDSESSION`) and starts the new tray. The installer workflow upgrades from the real 4.2.1 MSI to check this.
