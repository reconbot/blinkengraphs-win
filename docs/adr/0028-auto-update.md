# The app updates itself from GitHub Releases, after asking, and checks the MSI before running it

Since [ADR 0055](0055-the-command-line-is-its-own-program.md) only the app checks and installs; the `update` command and its notice are gone.

The owner asked for updates offered in the Panel and by the command line, installed with one click or one answer, stable releases by default and prereleases by choice. Research 09 §2 weighed winget, MSIX and Velopack; each replaces the dual-scope MSI (ADR 0010) or offers no in-app prompt. So the app reads GitHub Releases and runs the same MSI a person would download (`crates/update`).

## Checking

The tray asks GitHub's release list at launch, then once a day, while Settings → Updates allows it, and again when the prerelease choice changes. It offers the newest release newer than itself by `ipc::newer` (ADR 0027): never a draft, a prerelease only when opted in, and only one with this machine's MSI and that asset's SHA-256 `digest`. No account, no identifier; the unauthenticated limit of 60 requests an hour is far above a daily check. An administrator can turn all of this off by policy (ADR 0029).

It writes the result to `%LOCALAPPDATA%\blinkengraphs\updates\latest.json`. The command line reads that file, not the pipe, so it can name an update with no tray running, and after an interactive command it prints "blinkengraphs X is available; run `blinkengraphs update`" on stderr. It says nothing when stdout or stderr is not a console, with `--json`, or during `watch`, so scripts see no change.

## Installing

Nothing installs without the click or a `y`. `blinkengraphs update` checks GitHub itself, shows the version and its notes, asks, then installs; `--check` only reports, `--yes` skips the question (and is required when stdin is not a console), `--prerelease` includes prereleases for that run.

Before running the MSI, every check must pass, else the file is deleted:
1. **Size and SHA-256** match the asset GitHub published.
2. **Authenticode:** `WinVerifyTrust` with revocation accepts the signature.
3. **Publisher:** the MSI's leaf subject and trusted root equal those of the running exe's own signature. The pin travels with the build, so no name or root is hard-coded, and a renewed short-lived certificate still matches. An unsigned build (a local one) refuses to update, since it has nothing to compare with.
4. **Version:** the MSI's `ProductVersion` is the release's, in ADR 0027's numeric form.

These stop a replaced asset and a GitHub account compromised without the signing key. They don't stop a signed build of malicious code from `main`; research 09 §1 covers that.

`msiexec /i … /passive /norestart` then runs in the installed scope, found from the UpgradeCode's installed context: `ALLUSERS=2 MSIINSTALLPERUSER=1` for Just me, `ALLUSERS=1` for Everyone, which asks for elevation. Installing into the other scope would leave both products installed. The portable zip has no installed product, so it is told to download instead.

The command line starts `msiexec` and returns without waiting (the tray waits, ADR 0054): the command line's own exe must be free to replace. Restart Manager closes a running tray, and since the tray registers with `RegisterApplicationRestart`, it starts again on the new version. A tray that wasn't running stays stopped, as ADR 0024 asks of the command line. The install log is `updates\install.log`.
