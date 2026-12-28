# CI screenshots come from headless rendering of fixtures, not desktop capture

GitHub-hosted Windows runners may not provide an interactive desktop session. That is reported in community threads, not documented by GitHub, so confidence is low. A screenshot pipeline that depends on capturing the real tray would therefore be flaky. Instead, every visual (Meters, Taskbar Strip, Panel) is drawn from recorded or synthetic fixture data by the same rendering code the app uses, written to PNGs by a `screenshots` binary that runs on Windows CI and locally on Linux. A pull request renders with the `screenshots` label ([ADR 0051](0051-each-ci-run-earns-its-minutes.md)).

- **Pictures stay out of a clone.** A clone downloads every branch, and one `ci-screenshots` branch that kept every render had grown to most of the repository.
  - **A pull request's** go to `screenshots-pr-<number>`, one commit that each render replaces, and a comment shows them. `clean-screenshots.yml` deletes the branch a day after the pull request closes, merged or not, and the comment's pictures break.
  - **`main`'s** are a workflow artifact, kept 30 days.
  - **A release** carries them all in `blinkengraphs-<version>-screenshots.zip`, from its nearest rendered ancestor. Its notes show none. The installer test's pictures aren't in it.
  - **The README's** are the files in `docs/screenshots/`. `readme-screenshots.yml` puts `main`'s newest on the release pull request, so they change with each release. The spec's README shows some of them too.

A real-desktop capture job may be added later, but only as a best-effort extra.
