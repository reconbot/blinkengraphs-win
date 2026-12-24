<p align="center"><img src="https://raw.githubusercontent.com/reconbot/blinkengraphs/main/brand/icon.svg" width="96" height="96" alt="blinkengraphs icon: three bars in blue, green and light blue"></p>

<h1 align="center">blinkengraphs for Windows</h1>

<p align="center"><strong>Is it this PC, your Wi-Fi, or your internet provider?</strong></p>

<p align="center"><a href="https://github.com/reconbot/blinkengraphs-win/releases/latest"><b>Download</b></a> · <a href="#install">Install</a> · <a href="#using-it">Using it</a> · <a href="#command-line">Command line</a> · <a href="https://github.com/reconbot/blinkengraphs#download">Mac, iPhone and Apple TV</a></p>

blinkengraphs puts live CPU, memory, network, disk and latency graphs in the Windows 11 taskbar. When something feels slow, click a graph: it says in plain words where the trouble is.

<p align="center">
  <img src="https://raw.githubusercontent.com/reconbot/blinkengraphs-win/ci-screenshots/main/strip-upload-saturation.png" width="462" alt="The graphs on a dark and a light taskbar: CPU, memory, network, disk and ping, with ping in red">
</p>

<p align="center">
  <img align="top" src="https://raw.githubusercontent.com/reconbot/blinkengraphs-win/ci-screenshots/main/panel-isp-loss-overview.png" width="280" alt="The Panel during a provider fault: Gateway OK, 1.1.1.1 losing 23%: ISP problem">
  &nbsp;
  <img align="top" src="https://raw.githubusercontent.com/reconbot/blinkengraphs-win/ci-screenshots/main/panel-cpu-pinned-overview.png" width="280" alt="The Panel with the CPU pinned at 96%, and the busiest processes">
  &nbsp;
  <img align="top" src="https://raw.githubusercontent.com/reconbot/blinkengraphs-win/ci-screenshots/main/panel-isp-loss-network.png" width="280" alt="The Network tab: latency, throughput and a trace of each router on the way">
</p>

<p align="center"><sub>Left to right: a fault at the internet provider, an overloaded PC, and the network in detail.</sub></p>

- **An answer, not just numbers.** The Verdict compares checks of your router and the internet to tell local trouble from your provider's.
- **Always visible.** Graphs sit in the taskbar, or as tray icons.
- **History.** Scroll back from one minute to a year.
- **Light on the machine.** Native Rust: about 1% of one core and 21 MB of memory, [measured in CI](https://github.com/reconbot/blinkengraphs-win/actions/workflows/ci.yml).
- **Private.** No account, no telemetry, no administrator rights.

Inspired by [iStat Menus](https://bjango.com/mac/istatmenus/), [MenuMeters](https://github.com/yujitach/MenuMeters), [gping](https://github.com/orf/gping) and [mtr](https://www.bitwizard.nl/mtr/).

## Install

1. Open the [latest release](https://github.com/reconbot/blinkengraphs-win/releases/latest) and download the installer for your PC, under **Assets**:

   | Your PC | File |
   |---|---|
   | Intel or AMD (most PCs) | `blinkengraphs-<version>-x64.msi` |
   | Snapdragon or other Arm | `blinkengraphs-<version>-arm64.msi` |

   Not sure? **Settings → System → About → System type** says "x64-based processor" or "ARM-based processor".
2. Run it and choose **Just me** or **Everyone**. Builds are signed, but SmartScreen can still warn about a newly issued certificate until it builds reputation.
3. Click the graphs in the taskbar. If you don't see them, Windows has put them in the tray's overflow menu: drag them out, or choose **Settings → Taskbar → Show → Strip** in blinkengraphs.

It starts at sign-in. A newer release shows on the Overview with what's new in it; nothing installs until you say so. Uninstall it from Windows Settings like any app. Your settings stay.

A portable zip is in the same release; keep its programs together. Every push to `main` also publishes a prerelease on the [Releases page](https://github.com/reconbot/blinkengraphs-win/releases).

<details><summary>Silent install and uninstall</summary>

| Scope | Install | Uninstall |
|---|---|---|
| Per-user | `msiexec /i blinkengraphs-<version>-x64.msi /qn /norestart MSIINSTALLPERUSER=1 ALLUSERS=2` | `msiexec /x blinkengraphs-<version>-x64.msi /qn /norestart MSIINSTALLPERUSER=1 ALLUSERS=2` |
| Per-machine | `msiexec /i blinkengraphs-<version>-x64.msi /qn /norestart ALLUSERS=1` | `msiexec /x blinkengraphs-<version>-x64.msi /qn /norestart ALLUSERS=1` |

**Start at sign-in:** on unless the installer's Startup page is unchecked or `AUTOSTART=0` is passed. Switch it later in Windows Settings → Apps → Startup ([ADR 0041](docs/adr/0041-start-at-sign-in-is-an-install-option.md)).

**Managed installs:** add `UPDATES=0` to a per-machine install to turn updates off: no check, no offer, and Settings → Updates locked. It sets `DisableUpdates=1` (DWORD) under `HKLM\SOFTWARE\Policies\blinkengraphs`, which later upgrades keep; Intune or Group Policy can set that value, or the same under HKCU, directly ([ADR 0029](docs/adr/0029-managed-updates.md)).

</details>

<details><summary>Check where a file was built</summary>

`gh attestation verify <file> -R reconbot/blinkengraphs-win` confirms this repository's workflow built it. Signing is Azure Artifact Signing ([ADR 0026](docs/adr/0026-artifact-signing.md)).

</details>

## Using it

- Click a graph, or press `Ctrl+Alt+B`, to open the Panel. Click away or press `Esc` to close it.
- Click the Verdict to see each check it made, in order.
- Right-click a graph for Open, Settings and Quit.

| Section | In the taskbar | In the Panel |
|---|---|---|
| CPU | a bar per logical CPU and total % | per-core, kernel share, top processes |
| Memory | commit charge, paging in from disk | physical, compressed, top processes |
| Network | download and upload on the adapter in use | per adapter, errors |
| Disk | active time % | MB/s, response time, queue |
| Latency | round trip and loss to 1.1.1.1 | checks of your router and Cloudflare by ping, HTTPS and DNS, over IPv4 and IPv6; a sign-in page check; a trace of each hop; and your own Probes |

Every metric, Probe, interval, color and aggregate is configurable. Settings live in `%APPDATA%\blinkengraphs\config.toml`, and the Settings tab edits them live. History is `history-10.db` in the same folder.

## Themes

Pick a Light Theme and a Dark Theme, and the Panel switches between them with Windows. Hover a Theme in Settings to preview it.

<p align="center">
  <img align="top" src="https://raw.githubusercontent.com/reconbot/blinkengraphs-win/ci-screenshots/main/panel-themes-dark.png" width="420" alt="The Panel in each dark Theme: blinkengraphs, High contrast, Color-blind safe, GitHub, Dracula, SynthWave '84, Gruvbox, Everforest, Solarized and Hacker">
  &nbsp;
  <img align="top" src="https://raw.githubusercontent.com/reconbot/blinkengraphs-win/ci-screenshots/main/panel-themes-light.png" width="420" alt="The Panel in each light Theme, including Catppuccin Latte and Windows 95">
</p>

## Command line

The installer puts `blinkengraphs` on your PATH, and `blinken`, the same command with a shorter name. Start with `blinkengraphs status`, or `blinkengraphs probe example.com` for a live graph in the terminal.

<details><summary>Every command</summary>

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

</details>

`blinkengraphs.exe` is the command line; `blinkengraphs-tray.exe` is the app it starts ([ADR 0024](docs/adr/0024-command-line-and-tray.md)), only when asked. If the running app is another version, commands stop and say to run `blinkengraphs restart`, so two versions never share the same history and settings.

## Linux

The same command line runs on Linux, with no background app: it measures while it runs. Download `blinkengraphs-<version>-linux-x64.tar.gz` or `-linux-arm64.tar.gz` from the [Releases page](https://github.com/reconbot/blinkengraphs-win/releases), unpack it, and put `blinkengraphs` on your PATH. It is one file, for any distribution, and needs no root.

| Command | Does |
|---|---|
| `blinkengraphs status` | measure for about 10 seconds, then the verdict and every readout; `--json` for scripts |
| `blinkengraphs watch` | the same, kept up to date until Ctrl+C |
| `blinkengraphs probe [URL ...]` | the live graph and hops, as on Windows |
| `blinkengraphs get`, `set` | settings, in `~/.config/blinkengraphs/config.toml` |

If it says Linux doesn't let you ping, run the `sysctl` command it names. It keeps no History yet; `probe --log FILE` keeps a log. How it measures: [ADR 0052](docs/adr/0052-the-linux-command-line.md).

## Planned

- Text labels on Tray Icons and Strip cells where the graph alone doesn't say what it shows
- Elevated Extras: an optional LocalSystem companion service for per-process network bytes and UDP hop traces ([ADR 0008](docs/adr/0008-elevated-extras-via-companion-service.md))

## Repositories

| Repo | Contents |
|---|---|
| [blinkengraphs](https://github.com/reconbot/blinkengraphs) | Start here: what it is, downloads, and the shared spec |
| [blinkengraphs-win](https://github.com/reconbot/blinkengraphs-win) | Windows 11 app, and the Windows and Linux command line (Rust) |
| [blinkengraphs-mac](https://github.com/reconbot/blinkengraphs-mac) | macOS menu bar app and command line (Swift) |
| [blinkengraphs-ios](https://github.com/reconbot/blinkengraphs-ios) | iPhone, iPad and Apple TV app (Swift) |
| [blinkengraphs-kit](https://github.com/reconbot/blinkengraphs-kit) | Swift package the Apple apps share |

## For developers

- [`docs/PLAN.md`](docs/PLAN.md): decisions, defaults, architecture
- [`docs/adr/`](docs/adr/): why things are the way they are
- [`docs/research/`](docs/research/): prior art and the Rust/Windows stack, with sources

Screenshots are rendered by CI from demo data on every push to `main`.

## License

[MIT](LICENSE). The vendored `crates/softpanel` keeps its own license, MIT or Apache-2.0.
