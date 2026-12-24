# The Linux command line measures as it runs

The owner asked for a Linux command line. The rules, History, the engine and `probe` already built off Windows, so it is the same `blinkengraphs` program from this workspace, with Linux's own sockets and counters behind the seams Windows uses: `probe::Transport` (ADR 0016) and `collect::Collector`. `crates/netdev` holds what both need: interfaces and routes over rtnetlink.

- **No background app.** `status` runs the engine in its own process, with History in memory only, for about 8 seconds: a fault shows after `verdict.sustain_s` (5 s). It goes on up to 20 while a rule is firing and not yet shown, so it never says All clear over a fault it has seen. `watch` keeps the engine running. `start`, `restart`, `quit` and `update` say they don't apply, and nothing records History.
- **Every Probe goes out once more after the launch settles.** The Rounds sent during it are dropped (spec `rules/history.md`, Pauses), and the Captive-portal member's next would come after `status` has ended.
- **No root and no capabilities.** Echo requests use ping sockets, which `net.ipv4.ping_group_range` opens to every user on systemd distributions; where it doesn't, the command line says so and names the setting, and ICMP Probes and Hop Traces are skipped. Routers' answers come from the socket's error queue (`IP_RECVERR`), for ICMP and for TCP Hop Traces.
- **A Probe leaves from its Link** through `SO_BINDTODEVICE`, which any user may set since Linux 5.7. On an older kernel the default route's Link needs no binding, and others measure nothing.
- **`dns://system` asks the network's own server.** systemd-resolved lists only its stub in `/etc/resolv.conf`; its servers are in `/run/systemd/resolve/resolv.conf`, as ADR 0039 asks the adapter's. Any other resolver on this machine is asked as it is.
- **A Link's id is a hash of the interface's name.** The index changes with a restart, and there is no NET_LUID.
- **HTTPS is rustls with the distribution's certificates.** It follows no proxy setting, where WinHTTP on Windows follows the system's.

## Counters

| Metric | From | Note |
|---|---|---|
| CPU busy | `/proc/stat` | waiting for a disk is idle |
| `MemCommit` | `/proc/meminfo` | RAM and swap in use over both. Critical Memory Pressure at 90%, as commit charge is on Windows: Linux's own `Committed_AS` passes its limit on healthy machines |
| `MemPageIns` | `/proc/vmstat` | the larger of `pswpin` and `pgmajfault`, in pages. `pgpgin` counts every file read |
| Disks | `/proc/diskstats` | only those with a device behind them; the Section shows the busiest |

Low confidence in two: 90% of RAM and swap may be late on a machine with much swap, and `pgmajfault` misses pages read ahead, so heavy paging of mapped files reads low. The kernel's pressure stall information (`/proc/pressure/memory`) is the candidate if they prove wrong.

## Tested

In network namespaces as an unprivileged user, over two routers: a dead Gateway, 20% loss at the ISP, no way past the ISP, a sign-in page, a dead DNS server, a firewall refusing ICMP, no ping permission and no link. IPv6 beyond loopback, Wi-Fi, VPNs and real hardware are not tested yet.

## Considered options

- **A `blinkengraphs-linux` repository.** It would depend on these crates by tag, and each shared change would take two releases.
- **Swift, on blinkengraphs-kit.** Its Probe sockets are Network.framework's, so they and the terminal view would be written again.
- **A background service that records History.** The likely next step, for `export`, `series` and faults that come and go; the command line is useful without it.

## Release

`release.yml` builds x64 and arm64 on Linux, static against musl so one file runs on any distribution, and attaches a `.tar.gz` of each. They are not signed; the build attestation covers them.
