# `blinkengraphs ping` scrolls back in time

The full-screen `ping` can look back through everything it keeps (`--memory`, 24 h by default).

## Scrolling back

← and → move the graph half a window, Shift+← and Shift+→ a whole one, and End returns it to live. It goes back no further than a full window after the oldest round kept. While scrolled back, the legend and the hop table count only the rounds on the graph. That way a past spike's loss and jitter can be read off its own minutes. The graph's title says how far back it ends. Live, the figures count every round since the start, as before and as mtr does.

So that any span can be counted again, each point keeps its hops' round trips beside its own.

## No log view

The records stay in `--log` and in piped output, not on screen. A table of them in the TUI needed a second, much larger copy of what the graph keeps. A day of records with hops runs to hundreds of megabytes. To read records, use the file or pipe the output.
