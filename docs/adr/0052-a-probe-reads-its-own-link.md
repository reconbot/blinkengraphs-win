# A Probe set to an adapter reads its own Link

The spec's `via` lets each Probe, a Hop Trace included, name the adapter it goes out on (spec `rules/probe.md`, "Parameters"). ADR 0034 sent such a Probe there and filed its results under that Link, but the Panel, the Meters and the stats read the followed Link's, so a Hop Trace to another adapter said "Waiting for replies…" forever.

- **`History::link_of` decides which Link a Probe's readings come from:** its `via` adapter's, else the followed one. An adapter that isn't up has no Link, so its Probe shows nothing from another; its Hop Trace says "Ethernet is not connected".
- **The Prober restarts when any Link its groups run on changes,** not only the followed one, so a Probe starts when its adapter comes up.
- **Each row of a Probe Group picks its adapter,** Auto or one by name. Diagnostics keeps its one Adapter setting, because the Verdict judges one Link.
- **The Path's hops are Diagnostics' trace,** never a user's trace on another adapter.
- **`blinkengraphs probe` takes `via`** and records `no_route` while the adapter isn't up.

## HTTP and HTTPS can't be set to an adapter

`https://` goes through WinHTTP, which offers no choice of interface, so the picker is fixed at Auto for them and `probe` refuses `via`. Diagnostics' HTTPS members keep going where Windows routes them even while its Adapter is pinned.
