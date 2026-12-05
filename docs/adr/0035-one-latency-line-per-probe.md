# One latency line per Probe

Spec `rules/history.md` draws one line per Link of a key. Since ADR 0034, a Probe runs only on the followed Link, so at any moment its results belong to one Link. One line per Link then splits one Probe's history into a series per network, each empty outside its own stretch of time. A day spent on five networks, plus brief identities while a network was joined, filled the Latency legend with dozens of entries reading `p95 — 0%`.

This is a departure for this app's normal use (spec ADR 0002). It replaces the spec's "a graph draws one line per Link of the key":

- With no Link picked, the Panel draws one line per Probe across every Link it ran on (`History::series_of`). Raw results are pooled. Archive Rows that share a step are merged, as an Archive merges Rows.
- The legend reads the followed Link's stats. Hovering a line names the network it was measured on there, on ranges drawn from Raw.
- Picking a Link draws only that Link's results, named after it. The picker lists the Links with results in the shown range.
- A line with no result in the shown range is not drawn or listed.

No vector is voided: the vectors test the rules on given results, not how lines are grouped.

## Transient identities

Two causes of short-lived Link identities are also fixed:

- A just-joined Ethernet or Wi-Fi Gateway whose MAC isn't read yet waits up to 30 s for it (`engine::MAC_WAIT_S`), and records nothing in the meantime. The identity with the MAC then settles as usual. It previously recorded under an identity with no MAC, which lasted only until the MAC was read.
- A Round with no Link, sent while no Link carried the default route, is not recorded.

## Not changed

A Gateway is still named by its IPv4 address, or its IPv6 one when it has no IPv4 one. A brief loss of the IPv4 Gateway still gives an identity on the IPv6 Gateway, even though its MAC is the same router's. With one line per Probe, that identity only adds an entry to the picker, which didn't justify a breaking change to the spec's Link identity.
