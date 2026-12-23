# The Overview offers an update with its change log, and progress moves nothing

The tray checked daily, but the offer sat at the bottom of Settings, so only someone looking for an update found it. The owner asked for it on the Overview, for the change log when an update is selected, and for loading indicators that don't shift the layout. This extends ADR 0028 and ADR 0044.

- **Where:** the offer sits under the Verdict on the Overview, and in Settings → Updates. With nothing newer the Overview shows nothing.
- **Change log:** What's new unfolds it on the Overview; Settings always shows it. It covers every release since the running one, newest first, because a copy may be several behind. A prerelease's notes already cover everything since the last release, so earlier prereleases are left out.
- **Source:** the bodies in the release list the check already reads, so it costs no second request. `update::Notes` keeps the `###` headings and `*` items release-please writes, without commit scopes, links or screenshots. Release notes on GitHub opens the rest.
- **No shift:** a step's label takes the message's line and its bar the buttons' row. Check for updates is disabled while it works, not hidden. Settings has one status line that is always there: checking, why it failed (cut to one line, whole on hover), or when it last checked. A failed install does grow the box, because its reason is worth reading in full.
- **A failed check** is tried again in an hour, not a day: at sign-in the network is often not up yet.

## Considered options

- **A toast.** Rejected for now, as in ADR 0044: it needs app notification registration.
- **Rendering the release body as Markdown.** Rejected: most of it is CI screenshots, and it would need a Markdown widget and image downloads.
