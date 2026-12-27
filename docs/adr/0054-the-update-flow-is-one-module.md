# The update flow is one module, and the tray waits for Windows Installer

ADR 0028's pieces (check, download, verify, install) were tested, but their order, and which result wins when a click and the daily check overlap, lived in three threads in the tray with no tests. Two faults came of it:

- The tray started `msiexec` and forgot it. After a declined permission prompt or a failed MSI the step stayed "Installing", which keeps the buttons off, until the tray restarted.
- The daily check copied the state, waited on GitHub, then wrote the copy back over whatever a click had recorded meanwhile.

`update::Flow` now owns the state and the order, with GitHub and Windows Installer behind `update::Ports`; `update::win::Windows` is the real one, and the tests have one in memory. The tray asks it to `check`, `install` or `cancel`, gives it a `background` turn every ten minutes, and draws `now`.

- **The tray waits for `msiexec`.** An install that works closes the tray through Restart Manager first, so if `msiexec` ends and the tray is still there, the step becomes "Couldn't update" with the reason from [its exit code](https://learn.microsoft.com/windows/win32/msi/error-codes). The command line still doesn't wait: its own exe must be free to replace (ADR 0028).
- **A click wins.** A background check doesn't start while a click works, and its result is dropped if a click is working or a later check has already been kept.
- **Cancel doesn't wait.** A server that stops sending holds a read for up to five minutes, so Cancel ends the click at once and leaves its thread to run out. Each click has a number, and a thread whose number is no longer the newest changes nothing and starts no install. The owner chose this over a limit on the whole download, which would end a slow one that works. From Verifying on there is no Cancel: the MSI is on disk or with Windows Installer.
- **One click at a time.** The first step is set before the click returns, so a second one does nothing.

The command line keeps its own order in `cli/src/updating.rs`: it asks a question between the check and the download, and has nothing running beside it.
