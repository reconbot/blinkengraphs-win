# Each CI run earns its minutes

The owner asked for CI to build less. One change was compiled up to five times: x64 and arm64 in `ci.yml`, again in `installer.yml` and `screenshots.yml`, then all over on `main`, where `release.yml` builds both too.

- **Changes to only docs, Markdown or other workflows start no build.** No check is required on `main`, so a skipped workflow can't block a merge. If one becomes required, it has to stop using `paths`.
- **A pull request runs clippy and the tests, on x64.** The release build, exe sizes, Footprint (ADR 0007), tcp-hop and linkcheck only report, so they run on `main`. Run `ci` by hand on a branch to get its exes.
- **arm64 builds only in `release.yml`**, on `main`.
- **The installer test runs on a pull request only for the installer, command line, pipe and updater.** `main` runs it for the app too.
- **Screenshots are opt-in on a pull request.** The `screenshots` label renders them, and each later push until the label comes off. `main` renders every commit that can change a picture, so the pictures can be reviewed before a release.
- **A release carries its nearest rendered ancestor's screenshots.** `main_screenshots.sh` looks back from the tag, and waits for a render still running. [ADR 0004](0004-ci-screenshots-from-headless-rendering.md) says where each picture goes.
- **`docs`, `ci` and `test` commits publish no prerelease**, since the app they build is the one already published.
- **Artifacts last 3 days between release jobs and 7 days elsewhere**, not 90.

The cost: a break only on arm64, in the release profile, or in installing the app shows after the merge, as a red run on `main`.
