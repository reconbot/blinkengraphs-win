# `blinkengraphs ping` scrolls back in time and shows its records

The full-screen `ping` can look back through everything it keeps (`--memory`, 24 h by default) and read the records it logs.

## Scrolling back

← and → move the graph half a window, Shift+← and Shift+→ a whole one, and End returns it to live. It goes back no further than a full window after the oldest round kept. While scrolled back, the legend and the hop table count only the rounds on the graph. That way a past spike's loss and jitter can be read off its own minutes. The graph's title says how far back it ends. Live, the figures count every round since the start, as before and as mtr does.

So that any span can be counted again, each point keeps its hops' round trips beside its own.

## The log view

`l` swaps the graph and hops for a table of records: this run's, plus those replayed from `--log` for this run's targets. It needs no `--log` and never reads the file again. It follows the newest record until ↑, ↓, PgUp, PgDn or Home scroll it. Then new records don't move it, and End resumes following. Records other than `answered` show in red.

It keeps the latest 20 000 records, or fewer when `--memory` is shorter. A day of every record, hops included, would take hundreds of megabytes; the graph's points are much smaller, so the graph keeps the whole day.
