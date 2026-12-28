# The command line talks to the tray over a pipe, and starts it only when asked

**Status:** superseded by [ADR 0055](0055-the-command-line-is-its-own-program.md). The two programs in one folder remain; the pipe, its versions and the commands that used it are gone.

The owner wants `blinkengraphs status` in a terminal. A GUI-subsystem exe can't serve that: the shell doesn't wait for it, so its output lands after the prompt. So the app is two programs in one folder, as Tailscale ships `tailscale.exe` beside its GUI:

- **`blinkengraphs.exe`**, a console program: `start`, `restart`, `status`, `watch`, `--json`, `linkcheck`, `export`, `series`, `set`, `get`, `ping`, `version`, `update` (ADR 0028), `quit`. With no command it prints its version and help. Only `start` and `restart` launch the tray (5.2; before that, a bare run and `status` started it too).
- **`blinkengraphs-tray.exe`**, today's app. It measures, owns History and draws the Strip and Panel. The Run key and the Start menu shortcut start it.

A third program, the companion service, was planned and dropped (ADR 0008, ADR 0025).

The installer puts the folder on the user's PATH for Just me and on the machine's for Everyone. The portable download is a zip, since the two programs must stay side by side.

## The pipe

The tray serves `\\.\pipe\blinkengraphs-<user SID>-<session>` (`crates/ipc`). The user and session are in the name because pipe names are machine-wide, while the tray runs once per session. The checks follow Tailscale's `safesocket/pipe_windows.go` (research 08):

- **The tray** creates the first instance with `FILE_FLAG_FIRST_PIPE_INSTANCE`, so it fails, rather than joins, if another process holds the name. The pipe is owned by the user and grants access only to that user, which includes the right to create instances. It rejects remote clients. The next instance always exists before the current one is handed off, so the name is never free.
- **The command line** refuses a pipe that another user owns or that grants anyone else access: either would let another user be the one answering. It also checks that the server's PID is the one its Hello names.

`status` asks the tray rather than reading `history.db`: the tray's Raw is up to 5 s newer than the file. `export` and `series` (5.2) read the file's Rows themselves, read-only beside the tray's WAL writes, so they work with no tray running; with one running they need the same release, as below.

## Versions

`ping` sends its own probes through the same code as the tray, so it runs with no tray at all.

`set` and `get` (protocol 2) go through the tray when it runs, so a change is applied and saved by the one program that owns `config.toml`, exactly as its Settings tab would; with no tray, `set` edits the file, refusing one that doesn't parse. Keys are dotted paths through the file's TOML (`groups.0.enabled`), and a value keeps the type of the one it replaces.

Each side's first line is a Hello: role, the protocols it speaks (oldest and newest), its release, its commit, its PID. The protocol is a number bumped only for a change the older side can't ignore. New optional fields don't bump it, and unknown fields are ignored. The Hello and the `quit` request are frozen, so any two versions can identify each other and the newer one can ask the older to quit.

On meeting the tray (`ipc::meet`), the command line goes on only if both are the same release. Otherwise it stops with "the tray is X, this command line is Y; run `blinkengraphs restart`". Two releases sharing one `history.db` and `config.toml` could each write a format the other misreads, so a command that reads or changes what the tray does never runs across versions. `version`, `quit` and `restart` work with any tray, since the Hello and `quit` never change.

- **`start`:** starts the tray beside the command line. With the same release already running it says so and exits 0; with another release running it fails, naming `restart`.
- **`restart`:** quits whatever tray runs and starts this release's. It is the only way the command line replaces a tray, and it does so because you asked. Until 5.2 a newer command line restarted an older sibling tray on its own; that is gone.
- **Every other command** fails, naming `start`, when no tray runs.

Only one tray runs per session, whatever its release: a second finds the `Local\blinkengraphs-single-instance` mutex taken, asks the running one to show its Panel, and exits (`app/src/win.rs`).

## Upgrading from 4.2

4.2's `blinkengraphs.exe` was the tray, registered with `RegisterApplicationRestart` to relaunch itself after an installer closes it. After the upgrade that path is the command line, so Restart Manager's relaunch only prints the help; the new tray runs at the next sign-in, or now with `blinkengraphs start`. Few installs predate the command line, and the owner chose not to start the tray for them. A 4.2 tray still running has its session window but no pipe; the command line refuses to start a second tray beside it and says to quit it from its menu. The installer workflow upgrades from the real 4.2.1 MSI to check that the old tray closes and `start` runs the new one.
