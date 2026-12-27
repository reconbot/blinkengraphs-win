# One version everywhere, and a prerelease per push

A build's version used to come from `Cargo.toml`, which release-please changes only at a release. So a `main-latest` build said 4.2.1 while holding everything since. Its MSI then matched the real 4.2.1, and Windows Installer doesn't upgrade a same-version product. The owner asked for one version across the MSI, the file names and the tags, and for "prerelease" in place of "main".

- **Releases** stay as release-please cuts them: tag `v5.0.0`, files `blinkengraphs-5.0.0-x64.msi` and `.zip`, MSI version 5.0.0, and `blinkengraphs version` says 5.0.0.
- **Each push to `main`** (but see [ADR 0051](0051-each-ci-run-earns-its-minutes.md)) publishes a prerelease of the *next* version: the one release-please has pending, else the last release's next patch, plus the release workflow's run number. Tag `v5.0.0-prerelease.123`, files `blinkengraphs-5.0.0-prerelease.123-x64.msi`, and `blinkengraphs version` says `5.0.0-prerelease.123`. Semver sorts it below 5.0.0, and `ipc::newer` does too.
- **The MSI says 5.0.0.123.** Windows Installer versions are numbers only, and it ignores the fourth field when comparing, so `MajorUpgrade` allows same-version upgrades. Each prerelease, then the release, replaces the last.
- **The five newest prereleases are kept**, and older ones are deleted with their tags. The rolling `main-latest` is gone.
- **A tagged release doesn't wait for the last merge's prerelease.** Each has its own concurrency group in `release.yml`, because in the shared one a release waited up to 11 minutes, and a merge cancels a release still waiting. Merges still share a group, so only the newest one waiting builds. Publishing is one at a time.
- **One place sets it.** The release workflow's `version` job computes it once. The build passes it to the code as `BLINKENGRAPHS_VERSION`, read as `model::VERSION`, and to the MSI. Local builds report the crate's version.
