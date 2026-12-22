# blinkengraphs

Live CPU, memory, network, disk and latency graphs in the Windows 11 taskbar. When something feels slow, click a graph: the Panel says in plain words whether it's this PC, your Wi-Fi or router, or your internet provider.

<p align="center">
  <img src="https://raw.githubusercontent.com/reconbot/blinkengraphs-win/ci-screenshots/main/strip-upload-saturation.png" width="402" alt="The Taskbar Strip on a dark and a light taskbar: CPU, memory, network and ping graphs">
</p>

<p align="center">
  <img src="https://raw.githubusercontent.com/reconbot/blinkengraphs-win/ci-screenshots/main/panel-isp-loss-overview.png" width="280" alt="The Panel's Overview during ISP packet loss: the verdict reads Gateway OK, 1.1.1.1 losing 23%: ISP problem">
  &nbsp;
  <img src="https://raw.githubusercontent.com/reconbot/blinkengraphs-win/ci-screenshots/main/panel-isp-loss-network.png" width="280" alt="The Panel's Network tab with per-Probe latency and a hop trace">
</p>

- **Always visible.** Meters sit in the taskbar as a Strip, or as tray icons.
- **A verdict, not just numbers.** Probes to your gateway, Cloudflare and Quad9 over ICMP, TCP and DNS separate local trouble from upstream trouble; a hop trace shows where loss and latency spikes start.
- **A network window.** The tray menu's **Network** opens the Network View: the Verdict on the network, every Link and Probe, the Public Address, hop traces and a report to copy, laid out like the iOS app ([ADR 0047](docs/adr/0047-the-network-view-is-its-own-window.md)).
- **History.** Up to a year of rollups, browsable from one minute to all time.
- **Light on the machine.** Native Rust, no Administrator rights, no account, no telemetry.
- **Scriptable.** `blinkengraphs status --json` reads the same numbers.
- **Themes.** blinkengraphs, High contrast, Color-blind safe, GitHub, Dracula, SynthWave '84, Gruvbox, Everforest, Solarized, Hacker and Catppuccin Latte. Each colors the Panel as well as the graphs, and sets how lines, fills and cards are drawn. Pick a Light Theme and a Dark Theme; the Panel switches between them with Windows. Hover a Theme in Settings to preview it.

Inspired by iStat Menus, MenuMeters, gping and mtr. Screenshots are rendered by CI from fixture data on every push to `main`.

## Install

Download the MSI for your PC's processor from the [latest release](https://github.com/reconbot/blinkengraphs-win/releases/latest), run it, and choose **Just me** or **Everyone**. Every push to `main` also publishes a prerelease of the next version, such as `5.0.0-prerelease.123`, on the [Releases page](https://github.com/reconbot/blinkengraphs-win/releases). Settings survive uninstall. Builds are signed with Azure Artifact Signing ([ADR 0026](docs/adr/0026-artifact-signing.md)); a new certificate can still meet a SmartScreen warning until it builds reputation. `gh attestation verify <file> -R reconbot/blinkengraphs-win` checks where a file was built.

| Your PC | File |
|---|---|
| Intel or AMD (most PCs) | `blinkengraphs-<version>-x64.msi` |
| Snapdragon or other Arm | `blinkengraphs-<version>-arm64.msi` |

**Settings → System → About → System type** says which: "x64-based processor" or "ARM-based processor". The Arm installer on an Intel or AMD PC stops with "not supported by this processor type".

<details><summary>Silent install and uninstall</summary>

| Scope | Install | Uninstall |
|---|---|---|
| Per-user | `msiexec /i blinkengraphs-<version>-x64.msi /qn /norestart MSIINSTALLPERUSER=1 ALLUSERS=2` | `msiexec /x blinkengraphs-<version>-x64.msi /qn /norestart MSIINSTALLPERUSER=1 ALLUSERS=2` |
| Per-machine | `msiexec /i blinkengraphs-<version>-x64.msi /qn /norestart ALLUSERS=1` | `msiexec /x blinkengraphs-<version>-x64.msi /qn /norestart ALLUSERS=1` |

**Start at sign-in:** on unless the installer's Startup page is unchecked or `AUTOSTART=0` is passed. Switch it later in Windows Settings → Apps → Startup ([ADR 0041](docs/adr/0041-start-at-sign-in-is-an-install-option.md)).

**Managed installs:** add `UPDATES=0` to a per-machine install to turn updates off: no check, no offer, and Settings → Updates locked. It sets `DisableUpdates=1` (DWORD) under `HKLM\SOFTWARE\Policies\blinkengraphs`, which later upgrades keep; Intune or Group Policy can set that value, or the same under HKCU, directly ([ADR 0029](docs/adr/0029-managed-updates.md)).

</details>

The installer also puts `blinkengraphs` on your PATH, and `blinken`, the same command with a shorter name. The portable zip holds the same programs; keep them together.

## Command line

`blinkengraphs.exe` is the command line; `blinkengraphs-tray.exe` is the app it starts (ADR 0024).

| Command | Does |
|---|---|
| `blinkengraphs` | its version and help |
| `blinkengraphs start` | start the tray, unless it is already running |
| `blinkengraphs restart` | quit the running tray, whatever its version, and start this one |
| `blinkengraphs status` | the verdict, each readout and every Link's Probes; `--json` for scripts, as the spec's Verdict record with the rest beside it ([ADR 0043](docs/adr/0043-cli-output-is-the-spec-s-records.md)) |
| `blinkengraphs watch` | `status` every second until Ctrl+C; `--every S`, `--json` (one object per line) |
| `blinkengraphs linkcheck` | test routes and pinned sends on each network Link ([research 08](docs/research/08-tailscale.md)) |
| `blinkengraphs export [PATH]` | stored History as the spec's Export Rows, CSV or JSON Lines (`--format`), filtered by `--since`/`--until` (`24h`, `7d` or a UTC date), `--series GLOB` and `--resolution 5m\|1h\|1d`; `-` writes to stdout |
| `blinkengraphs series` | each stored series with its resolutions, first and last time and row count; the same filters, and `--json` |
| `blinkengraphs set --KEY=VALUE` | change settings by dotted key, such as `--appearance.theme.dark=dracula`; `--reset=KEY` restores a default. A running tray applies and saves them |
| `blinkengraphs get [KEY]` | every setting as TOML, or the ones named; `--json` |
| `blinkengraphs probe [URL ...]` | a live round-trip graph, as gping draws, above the hops to each Probe, as mtr lists them, with reverse DNS names. A Probe is a spec URL: `icmp://host`, `tcp://host:port`, `dns://host`, `http(s)://…` or `trace://host`; a bare host or `gateway` is ICMP ([ADR 0040](docs/adr/0040-probe-replaces-ping.md)). Keys add and remove Probes, switch panes and columns, pause, scroll the graph back through what's kept, its figures following ([ADR 0033](docs/adr/0033-ping-scroll-back.md)). `--log FILE` appends each round's spec Result record, with its traced hops, as CSV or JSON Lines, replaying the file's last 24 h (`--memory`) into the graphs first; nothing is written by default. Piped, stdout gets the same records; `--plain` prints lines and, after `--count N` rounds, a report ([ADR 0032](docs/adr/0032-ping-log.md), [ADR 0043](docs/adr/0043-cli-output-is-the-spec-s-records.md)). `[cli.probe]` in config.toml sets its defaults |
| `blinkengraphs version` | its version and the running tray's |
| `blinkengraphs update` | install a newer release after asking; `--check` only reports it ([ADR 0028](docs/adr/0028-auto-update.md)) |
| `blinkengraphs quit` | save and close the tray |

The command line starts the tray only when asked. If the tray is another version, commands stop and say to run `blinkengraphs restart`, so two versions never share the same history and settings.

## What it shows

| Section | Meter (always visible) | Panel (on click) |
|---|---|---|
| CPU | a bar per logical CPU and total % (or total % history) | per-core, kernel share, top processes |
| Memory | commit charge, paging in from disk | physical, compressed, top processes |
| Network | down/up on the followed adapter | per adapter, errors |
| Disk | active time % | MB/s, response time, queue |
| Latency | RTT + loss to 1.1.1.1 | Diagnostics: ICMP, HTTPS, DNS and trace Probes to the gateway and Cloudflare over IPv4 and IPv6, system DNS and the captive-portal check; Probe Groups of any URL Probes; per-hop trace |

Every metric, Probe, interval, color and aggregate is configurable. Nothing needs Administrator.

## Usage

- Click any Meter, or press `Ctrl+Alt+B`, to open the Panel. Click away or press `Esc` to close it.
- Right-click a Meter for Open, Settings and Quit.
- Settings live in `%APPDATA%\blinkengraphs\config.toml`; the Settings tab edits them live. History is stored in `history-10.db` in the same folder. Upgrading from before 10.0 starts both over, keeping the old settings as `config.pre-10.toml` ([ADR 0037](docs/adr/0037-settings-and-history-start-over-at-spec-10.md)).
- Windows 11 hides new tray icons in the overflow menu: drag them onto the taskbar, or set **Taskbar display** to **Strip**.

## Milestones

- [x] **M0: skeleton.** Cargo workspace, Windows CI for x64 and ARM64, screenshots from fixtures, release-please, rolling prereleases, TCP hop-trace spike ([ADR 0006](docs/adr/0006-tcp-hop-traces-experimental.md))
- [x] **M1: Tray Icons, Probes, Panel.**
  - Collectors (PDH, IP Helper) and ICMP/TCP/DNS probes with an ICMP hop trace
  - Verdict
  - egui Panel with Settings
  - Hotkey
  - Pause while locked, display off or screen saver running
- [x] **M2: Taskbar Strip and History.**
  - Strip docked in the taskbar, falling back to Tray Icons
  - History in SQLite: raw samples, then 5-minute, hourly and daily Rollups for a year, browsable in the Panel
- [x] **Customizing.** Per-Probe colors, time windows and aggregates (p99, p95, p50, avg, max)
- [x] **M3: Distribution.** One MSI for per-user or per-machine installs, starting at sign-in ([ADR 0010](docs/adr/0010-single-dual-mode-msi.md))
- [x] **5.0: command line and signing.** `blinkengraphs` command line over a named pipe ([ADR 0024](docs/adr/0024-command-line-and-tray.md)), signed builds ([ADR 0026](docs/adr/0026-artifact-signing.md))
- [ ] **Next:** text labels on Tray Icons and Strip cells where the graph alone doesn't say what it shows
- [ ] **M4: Elevated Extras.** Optional LocalSystem companion service for per-process network bytes and UDP hop traces ([ADR 0008](docs/adr/0008-elevated-extras-via-companion-service.md))

## Repositories

| Repo | Contents |
|---|---|
| [blinkengraphs](https://github.com/reconbot/blinkengraphs) | Landing page and shared spec: vocabulary, Verdict rules, test vectors, tokens, icon |
| [blinkengraphs-win](https://github.com/reconbot/blinkengraphs-win) | Windows 11 app (Rust) |
| [blinkengraphs-mac](https://github.com/reconbot/blinkengraphs-mac) | macOS menu bar app (planned) |
| [blinkengraphs-ios](https://github.com/reconbot/blinkengraphs-ios) | iOS network diagnosis app (planned) |

## Docs

- [`docs/PLAN.md`](docs/PLAN.md): decisions, defaults, architecture
- [`docs/adr/`](docs/adr/): why things are the way they are
- [`docs/research/`](docs/research/): prior art and the Rust/Windows stack, with sources

## License

MIT OR Apache-2.0
