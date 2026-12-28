# Changelog

## [10.0.0](https://github.com/reconbot/blinkengraphs-win/compare/v9.2.1...v10.0.0) (2026-12-28)


### ⚠ BREAKING CHANGES

* `blinkengraphs.exe` is gone; the command line is `blinken.exe`. An upgrade removes the old one.

### Features

* the command line is called blinken ([#190](https://github.com/reconbot/blinkengraphs-win/issues/190)) ([727a3e7](https://github.com/reconbot/blinkengraphs-win/commit/727a3e79ac7d289854792e32fa8f10710d24729d))


### Performance Improvements

* blinken.exe leaves SQLite out ([#192](https://github.com/reconbot/blinkengraphs-win/issues/192)) ([16a4702](https://github.com/reconbot/blinkengraphs-win/commit/16a47023414db990e9b03065a3b07fdd86f8f27f))

## [9.2.1](https://github.com/reconbot/blinkengraphs-win/compare/v9.2.0...v9.2.1) (2026-12-28)


### Bug Fixes

* **tray:** tray-icon 0.29 stops a timer that kept running after a hover ([#188](https://github.com/reconbot/blinkengraphs-win/issues/188)) ([8b5ec3f](https://github.com/reconbot/blinkengraphs-win/commit/8b5ec3f2ac73ce0ccd9921601be3c62462805e8f))

## [9.2.0](https://github.com/reconbot/blinkengraphs-win/compare/v9.1.0...v9.2.0) (2026-12-28)


### Features

* provider loss is counted in pings, and `domain` shows public contacts ([#186](https://github.com/reconbot/blinkengraphs-win/issues/186)) ([692efa4](https://github.com/reconbot/blinkengraphs-win/commit/692efa431e5723face5b04bad20e0aa1daabedae))


### Bug Fixes

* "p95" above the CPU, MEM and HD graphs is no longer cut in half, and the Verdict's dot is level with its headline ([692efa4](https://github.com/reconbot/blinkengraphs-win/commit/692efa431e5723face5b04bad20e0aa1daabedae))

## [9.1.0](https://github.com/reconbot/blinkengraphs-win/compare/v9.0.0...v9.1.0) (2026-12-28)


### Features

* `domain` lists the hostnames that public certificates name ([#185](https://github.com/reconbot/blinkengraphs-win/issues/185)) ([b997354](https://github.com/reconbot/blinkengraphs-win/commit/b9973546488def862d131ec51545f5ce6cae5564))
* Hacker's text no longer glows ([#183](https://github.com/reconbot/blinkengraphs-win/issues/183)) ([36c7493](https://github.com/reconbot/blinkengraphs-win/commit/36c7493b8a32814b82e03fcc2c5b8ca26fb1f433))

## [9.0.0](https://github.com/reconbot/blinkengraphs-win/compare/v8.10.0...v9.0.0) (2026-12-28)


### ⚠ BREAKING CHANGES

* the command line is its own program, with the ten commands ([#179](https://github.com/reconbot/blinkengraphs-win/issues/179))

### Features

* the command line is its own program, with the ten commands ([#179](https://github.com/reconbot/blinkengraphs-win/issues/179)) ([4fbff4d](https://github.com/reconbot/blinkengraphs-win/commit/4fbff4d83089f675b0afb299ea93ebf6f22959fa))

## [8.10.0](https://github.com/reconbot/blinkengraphs-win/compare/v8.9.0...v8.10.0) (2026-12-28)


### Features

* the spec's plain Verdict, judged by two hosts ([#174](https://github.com/reconbot/blinkengraphs-win/issues/174)) ([8e0da71](https://github.com/reconbot/blinkengraphs-win/commit/8e0da716ff0b9768e9f8c7c47bea2d059aecc3d2))

## [8.9.0](https://github.com/reconbot/blinkengraphs-win/compare/v8.8.4...v8.9.0) (2026-12-28)


### Features

* Hacker's text, dots and graph lines glow ([#172](https://github.com/reconbot/blinkengraphs-win/issues/172)) ([aadaf22](https://github.com/reconbot/blinkengraphs-win/commit/aadaf22b89dc1ca66476a26c10e5a114f74763d9))

## [8.8.4](https://github.com/reconbot/blinkengraphs-win/compare/v8.8.3...v8.8.4) (2026-12-27)


### Bug Fixes

* Cancel stops an update at once, even when the download is stuck ([#169](https://github.com/reconbot/blinkengraphs-win/issues/169)) ([2d8b06f](https://github.com/reconbot/blinkengraphs-win/commit/2d8b06fb2edad9956153cbc8cf8e4b54f1e20df2))
* History goes on after damage to its file or a wrong clock ([#171](https://github.com/reconbot/blinkengraphs-win/issues/171)) ([431033a](https://github.com/reconbot/blinkengraphs-win/commit/431033a4b01c72b09111f654b45f48f5ef9cb3ef))

## [8.8.3](https://github.com/reconbot/blinkengraphs-win/compare/v8.8.2...v8.8.3) (2026-12-27)


### Bug Fixes

* one deadline for a whole reply, and only printable names ([#167](https://github.com/reconbot/blinkengraphs-win/issues/167)) ([e33d517](https://github.com/reconbot/blinkengraphs-win/commit/e33d517cd45a02e03598839ebb43dd271836fc12))

## [8.8.2](https://github.com/reconbot/blinkengraphs-win/compare/v8.8.1...v8.8.2) (2026-12-26)


### Bug Fixes

* loss on the local network is not blamed on the ISP ([#164](https://github.com/reconbot/blinkengraphs-win/issues/164)) ([f0f8f78](https://github.com/reconbot/blinkengraphs-win/commit/f0f8f78f4db1f730d8daababcfc923980b65c981))

## [8.8.1](https://github.com/reconbot/blinkengraphs-win/compare/v8.8.0...v8.8.1) (2026-12-26)


### Bug Fixes

* a Probe that was never sent says so instead of 0% loss ([#160](https://github.com/reconbot/blinkengraphs-win/issues/160)) ([912632f](https://github.com/reconbot/blinkengraphs-win/commit/912632ff3f28f4fd6551b62fb3baacf3c7a0c768))
* an update that is declined or fails no longer sticks on Installing ([#161](https://github.com/reconbot/blinkengraphs-win/issues/161)) ([713d4ee](https://github.com/reconbot/blinkengraphs-win/commit/713d4eee58005184c44886d9c0181bc87a20ebcc))

## [8.8.0](https://github.com/reconbot/blinkengraphs-win/compare/v8.7.0...v8.8.0) (2026-12-26)


### Features

* latency is p95 of the last 10 s, in the Verdict and the Path too ([#159](https://github.com/reconbot/blinkengraphs-win/issues/159)) ([e657781](https://github.com/reconbot/blinkengraphs-win/commit/e6577812bd4a2b3fc9d5b715ae5478322f0a7825))


### Bug Fixes

* the Path ends at a Diagnostics Probe, never one of your own ([#157](https://github.com/reconbot/blinkengraphs-win/issues/157)) ([78b3157](https://github.com/reconbot/blinkengraphs-win/commit/78b3157bfe3014ab9ce7a16e97ed4a009f3d8661))

## [8.7.0](https://github.com/reconbot/blinkengraphs-win/compare/v8.6.0...v8.7.0) (2026-12-25)


### Features

* a Hop Trace or Probe set to an adapter shows that adapter's readings ([#153](https://github.com/reconbot/blinkengraphs-win/issues/153)) ([cbe599e](https://github.com/reconbot/blinkengraphs-win/commit/cbe599e24f0015bc1732eb9c58d9be1e519fd5b9))

## [8.6.0](https://github.com/reconbot/blinkengraphs-win/compare/v8.5.0...v8.6.0) (2026-12-23)


### Features

* **panel:** the Overview offers a newer release with its change log ([#149](https://github.com/reconbot/blinkengraphs-win/issues/149)) ([9c03ac6](https://github.com/reconbot/blinkengraphs-win/commit/9c03ac61eae805f26a766df74d7038309d752b46))
* the Verdict is a state machine that never says all clear unmeasured ([#148](https://github.com/reconbot/blinkengraphs-win/issues/148)) ([4d90fc4](https://github.com/reconbot/blinkengraphs-win/commit/4d90fc463946b10f6854391b5009a235f401daac))

## [8.5.0](https://github.com/reconbot/blinkengraphs-win/compare/v8.4.0...v8.5.0) (2026-12-22)


### Features

* **panel:** the Panel is the only window ([#145](https://github.com/reconbot/blinkengraphs-win/issues/145)) ([2bdc1c4](https://github.com/reconbot/blinkengraphs-win/commit/2bdc1c4dc6a267f61fc06b4f63e40d64d6d33996))

## [8.4.0](https://github.com/reconbot/blinkengraphs-win/compare/v8.3.0...v8.4.0) (2026-12-22)


### Features

* a latency graph under each Hop ([#144](https://github.com/reconbot/blinkengraphs-win/issues/144)) ([c81bbcc](https://github.com/reconbot/blinkengraphs-win/commit/c81bbccba236aabc26250c689d803ab2eba1917b))
* **meters:** the CPU Meter draws one bar per logical CPU ([#141](https://github.com/reconbot/blinkengraphs-win/issues/141)) ([883c933](https://github.com/reconbot/blinkengraphs-win/commit/883c9336b56f39996fc64c149e9b5f6cae4e34fc))
* **panel:** per-core bars on the Overview and System tabs ([#143](https://github.com/reconbot/blinkengraphs-win/issues/143)) ([e4f3576](https://github.com/reconbot/blinkengraphs-win/commit/e4f357655c16c7a69d8b6b775f0ad3b57376159f))

## [8.3.0](https://github.com/reconbot/blinkengraphs-win/compare/v8.2.0...v8.3.0) (2026-12-21)


### Features

* the Path follows the spec and shows in the Network View (spec 13.5.0) ([#138](https://github.com/reconbot/blinkengraphs-win/issues/138)) ([c797033](https://github.com/reconbot/blinkengraphs-win/commit/c7970334ae4bc7dadb526b04975c8dc530df08ac))


### Bug Fixes

* **panel:** the range picker sits under the rule walk, and no second goes unsampled ([#140](https://github.com/reconbot/blinkengraphs-win/issues/140)) ([c777615](https://github.com/reconbot/blinkengraphs-win/commit/c777615142813a33e23e1192462ee16d37675701))

## [8.2.0](https://github.com/reconbot/blinkengraphs-win/compare/v8.1.0...v8.2.0) (2026-12-20)


### Features

* **panel:** Sign in button on a Captive Portal Finding ([#136](https://github.com/reconbot/blinkengraphs-win/issues/136)) ([8dd37f4](https://github.com/reconbot/blinkengraphs-win/commit/8dd37f45e3ef0636e5cd2a5b8faaa9751d822b2f))

## [8.1.0](https://github.com/reconbot/blinkengraphs-win/compare/v8.0.0...v8.1.0) (2026-12-20)


### Features

* **panel:** show update progress with one bar and a state per step ([#131](https://github.com/reconbot/blinkengraphs-win/issues/131)) ([0b3ef79](https://github.com/reconbot/blinkengraphs-win/commit/0b3ef79902912456e7fd8cdf1bc7d0aa6d3797f1))
* **panel:** the Overview shows the Verdict's evidence, and fits its content ([#130](https://github.com/reconbot/blinkengraphs-win/issues/130)) ([c763cfe](https://github.com/reconbot/blinkengraphs-win/commit/c763cfe0ec8401098903f1997fb5e17ad6972ea9))
* record Episodes and list them as Recent events on the Overview ([#133](https://github.com/reconbot/blinkengraphs-win/issues/133)) ([2597ca7](https://github.com/reconbot/blinkengraphs-win/commit/2597ca707e740d39e4fcf528c66e21b327bc71f7))
* the Network View in a window of its own (spec 13.3.0) ([#134](https://github.com/reconbot/blinkengraphs-win/issues/134)) ([ea00355](https://github.com/reconbot/blinkengraphs-win/commit/ea00355c0063c8b5a866541c1bce184f6bd7df74))


### Bug Fixes

* **panel:** screenshot review fixes for the Overview and Network View ([#135](https://github.com/reconbot/blinkengraphs-win/issues/135)) ([e95ca00](https://github.com/reconbot/blinkengraphs-win/commit/e95ca00e3fef8b2dcd188dfa756aea1f1f6570d9))

## [8.0.0](https://github.com/reconbot/blinkengraphs-win/compare/v7.3.0...v8.0.0) (2026-12-14)


### ⚠ BREAKING CHANGES

* export columns, status --json's at and Finding spellings, and the probe log format change; logs from before 8.0 aren't replayed.

### Features

* adopt spec 13: Settling fixes and the spec's records for CLI output ([#128](https://github.com/reconbot/blinkengraphs-win/issues/128)) ([029f9a6](https://github.com/reconbot/blinkengraphs-win/commit/029f9a6756a18cec69037b201e5528e4e6d3d035))

## [7.3.0](https://github.com/reconbot/blinkengraphs-win/compare/v7.2.0...v7.3.0) (2026-12-14)


### Features

* adopt spec 12.0.0: the Verdict settles, Findings sustain 5 s and hold 15 s ([#126](https://github.com/reconbot/blinkengraphs-win/issues/126)) ([1b253bc](https://github.com/reconbot/blinkengraphs-win/commit/1b253bc10bd4b2f6523fafaf2ff2db28f63306e7))


### Bug Fixes

* **panel:** the open Verdict rules scroll with the page ([#125](https://github.com/reconbot/blinkengraphs-win/issues/125)) ([8d190bc](https://github.com/reconbot/blinkengraphs-win/commit/8d190bca7840ba5e2787fa6e9509bc9e164dcb96))

## [7.2.0](https://github.com/reconbot/blinkengraphs-win/compare/v7.1.0...v7.2.0) (2026-12-14)


### Features

* a rule clicked in the Verdict scrolls to its data and flashes it ([#123](https://github.com/reconbot/blinkengraphs-win/issues/123)) ([c9797fd](https://github.com/reconbot/blinkengraphs-win/commit/c9797fd4fa04e12681b757cc582b80c2e8730e80))
* adopt spec 11.0.0: Verdict headlines name the URL; CPU reports busy only ([#121](https://github.com/reconbot/blinkengraphs-win/issues/121)) ([75cd7a6](https://github.com/reconbot/blinkengraphs-win/commit/75cd7a66b365af6323e6e3f60a60b82debac2594))
* click the Verdict to see the rules it checked ([#122](https://github.com/reconbot/blinkengraphs-win/issues/122)) ([f0deba7](https://github.com/reconbot/blinkengraphs-win/commit/f0deba7c900626acd519cafd95e398d56a407519))
* Panel cards line up in rows; throughput names its Link; Public Address refresh and copy; taskbar click reopens where it was ([#117](https://github.com/reconbot/blinkengraphs-win/issues/117)) ([7ad1b90](https://github.com/reconbot/blinkengraphs-win/commit/7ad1b90e4a46f18fdff3965acd5a9744c11aa693))
* **panel:** mark where a graph's hover tooltip reads ([#124](https://github.com/reconbot/blinkengraphs-win/issues/124)) ([c4beacb](https://github.com/reconbot/blinkengraphs-win/commit/c4beacb07ccd6049c33865a30a91f8117eb9b6e2))
* pin the Panel open; Updates live in Settings with Check now; lower Verdict lines stay readable ([#120](https://github.com/reconbot/blinkengraphs-win/issues/120)) ([2e10f8a](https://github.com/reconbot/blinkengraphs-win/commit/2e10f8a246ebc1b44fc255bfcd294f1170a5b853))


### Bug Fixes

* HTTPS Probes reach IPv6 literals; probe exits quietly; hops end at the host; tray names itself in Startup apps ([#119](https://github.com/reconbot/blinkengraphs-win/issues/119)) ([d9b6593](https://github.com/reconbot/blinkengraphs-win/commit/d9b6593fab0853e028ec11f6192368a17b5f2610))
* the Update button checks for the newest release before installing ([#116](https://github.com/reconbot/blinkengraphs-win/issues/116)) ([7f6b12d](https://github.com/reconbot/blinkengraphs-win/commit/7f6b12d6e64219b2242bd7afeec4e3e82a6a02d1))

## [7.1.0](https://github.com/reconbot/blinkengraphs-win/compare/v7.0.0...v7.1.0) (2026-12-09)


### Features

* adopt spec 10.2.0: Wake Delay after waking or starting at sign-in; a cellular Link has no Gateway ([#115](https://github.com/reconbot/blinkengraphs-win/issues/115)) ([90d6026](https://github.com/reconbot/blinkengraphs-win/commit/90d602627ee31e8b498b3a2fbf5cf70eb2bf2a76))
* choose whether to start at sign-in when installing ([#111](https://github.com/reconbot/blinkengraphs-win/issues/111)) ([37c506b](https://github.com/reconbot/blinkengraphs-win/commit/37c506b17fdef98a06384718849099904ce373af))
* Impact counts disk; screenshot review fixes for the Panel and Strip ([#113](https://github.com/reconbot/blinkengraphs-win/issues/113)) ([f15ec13](https://github.com/reconbot/blinkengraphs-win/commit/f15ec1372ab2b2ad8519fa24c08d5fc57a8c49a0))

## [7.0.0](https://github.com/reconbot/blinkengraphs-win/compare/v6.0.0...v7.0.0) (2026-12-08)


### ⚠ BREAKING CHANGES

* config.toml starts over at schema 10, the old file kept as config.pre-10.toml, and History starts again in history-10.db (ADR 0037). `blinkengraphs ping` is replaced by `blinkengraphs probe`, which takes Probe URLs; `--tcp`, `--dns` and `[cli.ping]` are gone (ADR 0040). An explicit timeout_ms is capped at max_timeout_ms (ADR 0038).
* adopt spec 9.0.0: HTTPS Probe, failed share, labels ([#109](https://github.com/reconbot/blinkengraphs-win/issues/109))

### Features

* adopt spec 10.0.0, Probes as URLs ([#110](https://github.com/reconbot/blinkengraphs-win/issues/110)) ([c231bed](https://github.com/reconbot/blinkengraphs-win/commit/c231bed75866eef1c967ce4773fc86abf9875c8b))
* adopt spec 9.0.0: HTTPS Probe, failed share, labels ([#109](https://github.com/reconbot/blinkengraphs-win/issues/109)) ([fb93b76](https://github.com/reconbot/blinkengraphs-win/commit/fb93b762e4d51b7ed38d768a33d0787a4c1a1668))
* fold runs of silent hops into one row ([#106](https://github.com/reconbot/blinkengraphs-win/issues/106)) ([85433cd](https://github.com/reconbot/blinkengraphs-win/commit/85433cd1071a4b476557f24da595f56a93d9da08))
* **panel:** Overview, System and Network tabs ([#107](https://github.com/reconbot/blinkengraphs-win/issues/107)) ([5fde5cd](https://github.com/reconbot/blinkengraphs-win/commit/5fde5cd6639095058033671e876368d742a395f1))

## [6.0.0](https://github.com/reconbot/blinkengraphs-win/compare/v5.2.0...v6.0.0) (2026-12-05)


### ⚠ BREAKING CHANGES

* **ping:** `ping --json` writes log records, not its own reply objects and report.
* **ping:** `ping --json` writes log records (ADR 0032), not its own per-reply objects and final report.

### Features

* **cli:** blinken, a short name for the command line ([#93](https://github.com/reconbot/blinkengraphs-win/issues/93)) ([73ad4f5](https://github.com/reconbot/blinkengraphs-win/commit/73ad4f5c6ba4e07cb5de2f81c1335ee09b8ffee8))
* **engine:** Probes run on the followed Link alone ([#97](https://github.com/reconbot/blinkengraphs-win/issues/97)) ([71f8029](https://github.com/reconbot/blinkengraphs-win/commit/71f802941df195e3c879115eda1a8cbe51ccc7b4))
* **panel:** draw one latency line per Probe across networks ([#105](https://github.com/reconbot/blinkengraphs-win/issues/105)) ([ade3cf1](https://github.com/reconbot/blinkengraphs-win/commit/ade3cf1343e87ce16a13c5c741d3146c3b6c010c))
* **panel:** Settings regrouped and aligned, Quit moves into Settings, Theme hover previews the taskbar ([#89](https://github.com/reconbot/blinkengraphs-win/issues/89)) ([06df652](https://github.com/reconbot/blinkengraphs-win/commit/06df6529c30521d925218cfa2bbcae8f614f77d7))
* **ping:** [cli.ping] settings, URI targets and reverse DNS names ([#94](https://github.com/reconbot/blinkengraphs-win/issues/94)) ([ca5e334](https://github.com/reconbot/blinkengraphs-win/commit/ca5e3344d1a839236e853b7cbb8a1fb81caadfca))
* **ping:** log every reply and hop, replay it, and pipe records ([#95](https://github.com/reconbot/blinkengraphs-win/issues/95)) ([5d90c8e](https://github.com/reconbot/blinkengraphs-win/commit/5d90c8e8cfc144011e4cc13af8b084b169f1ab81))
* **ping:** log what each answer said ([#96](https://github.com/reconbot/blinkengraphs-win/issues/96)) ([00d043a](https://github.com/reconbot/blinkengraphs-win/commit/00d043ac02e762b8e79d96cf684956029dff39fb))
* **ping:** scroll the graph back in time in the TUI ([6759717](https://github.com/reconbot/blinkengraphs-win/commit/67597172fd5998d5828dace618b16b1fac9570f9))
* **probe:** a send the OS refuses is denied, not loss ([#92](https://github.com/reconbot/blinkengraphs-win/issues/92)) ([2b28406](https://github.com/reconbot/blinkengraphs-win/commit/2b284064ffce7713a5401926adf1ef3e73458d2e))


### Bug Fixes

* **engine:** a wall-clock gap between ticks is a missed sleep ([#91](https://github.com/reconbot/blinkengraphs-win/issues/91)) ([b83af53](https://github.com/reconbot/blinkengraphs-win/commit/b83af535c384dcba91d63c9748fcbbf0710edacc))
* **panel:** hovering Hacker in the Theme list no longer makes it jump ([#87](https://github.com/reconbot/blinkengraphs-win/issues/87)) ([00086de](https://github.com/reconbot/blinkengraphs-win/commit/00086de1157e63abb451ded23764e838c5293f2f))
* **panel:** leave latency lines with no result in range out of the legend ([#104](https://github.com/reconbot/blinkengraphs-win/issues/104)) ([8f114fc](https://github.com/reconbot/blinkengraphs-win/commit/8f114fc7023d4cac70f7bb65cf70e698bbe6ea2a))
* **ping:** replay what the graph saw, read long logs safely, and forget names on a new network ([#103](https://github.com/reconbot/blinkengraphs-win/issues/103)) ([a47279d](https://github.com/reconbot/blinkengraphs-win/commit/a47279d56f72065e21bc641d45e4572b034ee31b))

## [5.2.0](https://github.com/reconbot/blinkengraphs-win/compare/v5.1.0...v5.2.0) (2026-12-03)


### Features

* `blinkengraphs export` and `series`, and a Save dialog for the Panel's export ([cbfefe7](https://github.com/reconbot/blinkengraphs-win/commit/cbfefe74231b47f956b6987b0dfd213249825213))
* `blinkengraphs ping`, a live round-trip graph and hop table in the terminal ([cbfefe7](https://github.com/reconbot/blinkengraphs-win/commit/cbfefe74231b47f956b6987b0dfd213249825213))
* `blinkengraphs set` and `get` for settings by dotted key ([cbfefe7](https://github.com/reconbot/blinkengraphs-win/commit/cbfefe74231b47f956b6987b0dfd213249825213))
* blinkengraphs start and restart; the command line never starts or replaces the tray on its own ([#79](https://github.com/reconbot/blinkengraphs-win/issues/79)) ([7ca24c0](https://github.com/reconbot/blinkengraphs-win/commit/7ca24c0c670f60c6822a62daaf7bcb792d4b95ac))
* **themes:** spec 8.0.0 Themes with Style, a Light and a Dark Theme, and hover preview ([#86](https://github.com/reconbot/blinkengraphs-win/issues/86)) ([2457c0f](https://github.com/reconbot/blinkengraphs-win/commit/2457c0f367ac33cd2bd0793448b4ff8297c58f70))
* **update:** managed installs turn updates off by policy ([#84](https://github.com/reconbot/blinkengraphs-win/issues/84)) ([a7a5d89](https://github.com/reconbot/blinkengraphs-win/commit/a7a5d89622defddb638debe8fb9120e42c96f57e))
* updates from GitHub Releases, offered in the Panel and by `blinkengraphs update` ([#81](https://github.com/reconbot/blinkengraphs-win/issues/81)) ([36cfdcb](https://github.com/reconbot/blinkengraphs-win/commit/36cfdcb6dea1933ebf3ada3ce458d93abd08ff77))


### Bug Fixes

* **ci:** prerelease notes carry the changelog since the last release, and screenshots ([#85](https://github.com/reconbot/blinkengraphs-win/issues/85)) ([35d2aad](https://github.com/reconbot/blinkengraphs-win/commit/35d2aad01b38aa39da56a0defc5d707648420a89))
* **ci:** screenshots in release notes again ([#83](https://github.com/reconbot/blinkengraphs-win/issues/83)) ([5eb658e](https://github.com/reconbot/blinkengraphs-win/commit/5eb658e059c01cac5826ddb5f6faeec7e7e76d71))

## [5.1.0](https://github.com/reconbot/blinkengraphs-win/compare/v5.0.0...v5.1.0) (2026-12-03)


### Features

* bare CLI shows version and help; Settings can clear history and reset; Target presets as you type ([#75](https://github.com/reconbot/blinkengraphs-win/issues/75)) ([2e44b95](https://github.com/reconbot/blinkengraphs-win/commit/2e44b950ee89393452489111687f0d506e2357c1))
* Themes from the spec: Hacker, Miami, Solarized, Kanagawa, Nord, Everforest, Catppuccin Frappé ([#78](https://github.com/reconbot/blinkengraphs-win/issues/78)) ([111ecf3](https://github.com/reconbot/blinkengraphs-win/commit/111ecf317d78b2ca6a5c2432ddab047905b85e92))


### Bug Fixes

* a dark Strip or tray icon on a light taskbar draws its own dark background ([#72](https://github.com/reconbot/blinkengraphs-win/issues/72)) ([24bdc31](https://github.com/reconbot/blinkengraphs-win/commit/24bdc312cbb3ab67272fb6238e57cc3d82321c42))

## [5.0.0](https://github.com/reconbot/blinkengraphs-win/compare/v4.2.1...v5.0.0) (2026-12-02)


### ⚠ BREAKING CHANGES

* release asset names carry the version, and main-latest is replaced by per-push prereleases.
* the portable download is now a zip holding both programs, and the tray's process is blinkengraphs-tray.exe.

### Features

* blinkengraphs.exe is now a command line that starts the tray and reads its status over a pipe ([#63](https://github.com/reconbot/blinkengraphs-win/issues/63)) ([8746946](https://github.com/reconbot/blinkengraphs-win/commit/87469466be600ee4ded59c507188090de973a570))
* drag the Panel taller or shorter and it remembers; Settings shows only the active Surface's Readouts ([#67](https://github.com/reconbot/blinkengraphs-win/issues/67)) ([8ec4c3e](https://github.com/reconbot/blinkengraphs-win/commit/8ec4c3e9c99f9c6fcf6dadbb5ac42e1a852639ba))
* one version for the app, the MSI, the file names and the tag; a prerelease per push replaces main-latest ([#71](https://github.com/reconbot/blinkengraphs-win/issues/71)) ([40036f8](https://github.com/reconbot/blinkengraphs-win/commit/40036f87db042b1e5cb9ef0c48aa1c1f8a1fd2b1))
* the Panel always opens on Overview; signing setup uses a managed identity ([#69](https://github.com/reconbot/blinkengraphs-win/issues/69)) ([0f95a06](https://github.com/reconbot/blinkengraphs-win/commit/0f95a064d641e4265ae049aca1eb5687a797cc2f))
* the Panel opens 780 points tall, or as tall as the screen's work area allows ([#68](https://github.com/reconbot/blinkengraphs-win/issues/68)) ([97a9cfd](https://github.com/reconbot/blinkengraphs-win/commit/97a9cfd72fed62cd4e38c37404e1173457b439fc))


### Bug Fixes

* signing logs in to Azure without a subscription ([#70](https://github.com/reconbot/blinkengraphs-win/issues/70)) ([6daf0e9](https://github.com/reconbot/blinkengraphs-win/commit/6daf0e9c21ec25a3d823d075f440c2e63236c3f2))

## [4.2.1](https://github.com/reconbot/blinkengraphs-win/compare/v4.2.0...v4.2.1) (2026-11-23)


### Bug Fixes

* the Strip and tray icons follow the taskbar's light or dark, with their own Taskbar theme setting ([#61](https://github.com/reconbot/blinkengraphs-win/issues/61)) ([fc7a8e6](https://github.com/reconbot/blinkengraphs-win/commit/fc7a8e67657739f0ef6c46bc6f85132e6d9d4184))

## [4.2.0](https://github.com/reconbot/blinkengraphs-win/compare/v4.1.0...v4.2.0) (2026-11-23)


### Features

* Hop rows and Link changes kept in Raw; throughput per Link ([#58](https://github.com/reconbot/blinkengraphs-win/issues/58)) ([979d11a](https://github.com/reconbot/blinkengraphs-win/commit/979d11a79b03ea1573d2601377ae7359b1043242))
* tools/linkcheck measures routes, pinned sends and resume timing on a real machine ([#60](https://github.com/reconbot/blinkengraphs-win/issues/60)) ([73991fa](https://github.com/reconbot/blinkengraphs-win/commit/73991faecd0a85f23a653e133f84efa4c5c8dcb4))

## [4.1.0](https://github.com/reconbot/blinkengraphs-win/compare/v4.0.0...v4.1.0) (2026-11-23)


### Features

* Public Address on the Network tab; graphs show values on hover, gray gaps, dark by default ([#56](https://github.com/reconbot/blinkengraphs-win/issues/56)) ([792b267](https://github.com/reconbot/blinkengraphs-win/commit/792b2673c7be2d3193f84a29dfe83ba4a65cb9d0)), closes [#29](https://github.com/reconbot/blinkengraphs-win/issues/29)

## [4.0.0](https://github.com/reconbot/blinkengraphs-win/compare/v3.0.1...v4.0.0) (2026-11-23)


### ⚠ BREAKING CHANGES

* the CPU, Disk and paging Metrics are renamed and paging is now bytes/s, so History restarts those three series.

### Features

* a Link's identity includes its Gateway's MAC address; pin spec v6.1.0 ([#55](https://github.com/reconbot/blinkengraphs-win/issues/55)) ([846103b](https://github.com/reconbot/blinkengraphs-win/commit/846103bccc8748ca864bcb9f9d8169223d6b2edc))
* spec 6.0.0: VPN Gateway, Link settle, Raw marks, first-launch Pause, and platform-neutral Local Metrics ([#53](https://github.com/reconbot/blinkengraphs-win/issues/53)) ([60cbaa1](https://github.com/reconbot/blinkengraphs-win/commit/60cbaa116a61e6c9485b1370d6b5d7840dea9f21))

## [3.0.1](https://github.com/reconbot/blinkengraphs-win/compare/v3.0.0...v3.0.1) (2026-11-23)


### Bug Fixes

* graph axes no longer grow every frame; no unlinked duplicate lines; Settings shows the version ([#51](https://github.com/reconbot/blinkengraphs-win/issues/51)) ([abbb486](https://github.com/reconbot/blinkengraphs-win/commit/abbb48602e5bffbf2fc9398ca8eb44a4a9be39b7))

## [3.0.0](https://github.com/reconbot/blinkengraphs-win/compare/v2.0.0...v3.0.0) (2026-11-22)


### ⚠ BREAKING CHANGES

* history.db starts empty; Minutes from earlier versions are dropped, and the rollup_days setting is replaced by archive_days.

### Features

* every Link is measured on its own interface; History, stats and graphs per Link ([#48](https://github.com/reconbot/blinkengraphs-win/issues/48)) ([49ae234](https://github.com/reconbot/blinkengraphs-win/commit/49ae2343fb7491d701014a161d092c742e0ac255)), closes [#40](https://github.com/reconbot/blinkengraphs-win/issues/40)
* History is Raw plus Archives in SQLite; graphs draw one source per range ([#44](https://github.com/reconbot/blinkengraphs-win/issues/44)) ([723019e](https://github.com/reconbot/blinkengraphs-win/commit/723019e4449f759b76c03462cf64df34ecddf51f)), closes [#40](https://github.com/reconbot/blinkengraphs-win/issues/40)
* Pauses: suspend, resume, idle rest, shutdown and kills are not measured, and Rounds they cut record nothing ([#45](https://github.com/reconbot/blinkengraphs-win/issues/45)) ([6484669](https://github.com/reconbot/blinkengraphs-win/commit/6484669b811ccc41c703a803ecc1f5a540c4eae4)), closes [#40](https://github.com/reconbot/blinkengraphs-win/issues/40)
* spec 5.1.0: stats from now, Resuming Verdict, tie rule, and pure Pause, Archive and graph-range cores ([#42](https://github.com/reconbot/blinkengraphs-win/issues/42)) ([a04dd04](https://github.com/reconbot/blinkengraphs-win/commit/a04dd047da9467d44560809b06e56200c1de401d)), closes [#40](https://github.com/reconbot/blinkengraphs-win/issues/40)
* TCP and UDP Probes are a checkbox with a port beside it ([#47](https://github.com/reconbot/blinkengraphs-win/issues/47)) ([94280d0](https://github.com/reconbot/blinkengraphs-win/commit/94280d0aa38463559b82668d4979dd272c1efda8))

## [2.0.0](https://github.com/reconbot/blinkengraphs-win/compare/v1.5.0...v2.0.0) (2026-11-22)


### ⚠ BREAKING CHANGES

* history and RTTs follow spec 3.0.0: fixed-beat rounds, one percentile rank, whole-ms RTTs, minutes written once complete, graph seam where storage ends ([#38](https://github.com/reconbot/blinkengraphs-win/issues/38))

### Features

* history and RTTs follow spec 3.0.0: fixed-beat rounds, one percentile rank, whole-ms RTTs, minutes written once complete, graph seam where storage ends ([#38](https://github.com/reconbot/blinkengraphs-win/issues/38)) ([2bbb58a](https://github.com/reconbot/blinkengraphs-win/commit/2bbb58a82ffca8ec437d399aad6b266a0dac70f5))

## [1.5.0](https://github.com/reconbot/blinkengraphs-win/compare/v1.4.0...v1.5.0) (2026-11-22)


### Features

* every default comes from the merged defaults; Graph aggregate p95; graphs name their aggregate ([#32](https://github.com/reconbot/blinkengraphs-win/issues/32)) ([749e31c](https://github.com/reconbot/blinkengraphs-win/commit/749e31c6ea1a6b3ccba48c5a88531d55726c230f))
* live Captive Portal check feeds the Verdict ([#34](https://github.com/reconbot/blinkengraphs-win/issues/34)) ([709545e](https://github.com/reconbot/blinkengraphs-win/commit/709545e2d970829a385d23ebbc02b0ee3d236f9a))
* pass spec v1.7.0 vectors read from the spec; Captive Portal Finding and Public Address reading ([#30](https://github.com/reconbot/blinkengraphs-win/issues/30)) ([f50b995](https://github.com/reconbot/blinkengraphs-win/commit/f50b99576c7211b2bbd5be1c4cc7c28e68621225))
* silent upgrades relaunch the app; software Panel without OpenGL 2.0 ([#24](https://github.com/reconbot/blinkengraphs-win/issues/24)) ([4d03254](https://github.com/reconbot/blinkengraphs-win/commit/4d03254e5bf955e1dfccb23fb0188b2c813e3963))
* Theme colors come from the spec's tokens; an explicit Light or Dark applies to Meters too ([#31](https://github.com/reconbot/blinkengraphs-win/issues/31)) ([a04d530](https://github.com/reconbot/blinkengraphs-win/commit/a04d530547083a2b5414554b939c3592a4120e7c))
* VPN Fault Domain in the Verdict (no Windows VPN detection yet) ([#22](https://github.com/reconbot/blinkengraphs-win/issues/22)) ([dadeb72](https://github.com/reconbot/blinkengraphs-win/commit/dadeb729c2258509f5a8f03a8c35abfc7a026cdf))

## [1.4.0](https://github.com/reconbot/blinkengraphs-win/compare/v1.3.0...v1.4.0) (2026-11-22)


### Features

* defaults from the spec's defaults.json with defaults.override.json merged over it ([#19](https://github.com/reconbot/blinkengraphs-win/issues/19)) ([eb3f313](https://github.com/reconbot/blinkengraphs-win/commit/eb3f313efe1473a9034a8eececebea9f5a4b1104))
* MSI installer for per-user or per-machine installs, with the spec's brand icon ([#18](https://github.com/reconbot/blinkengraphs-win/issues/18)) ([a56dbdd](https://github.com/reconbot/blinkengraphs-win/commit/a56dbddd26d783c7f207f84c47350410642f13a8))
* Offline Fault Domain, IPv6 Probes and Hop Trace, per-family Verdict rule, Hop names; pin spec v1.4.0 ([#21](https://github.com/reconbot/blinkengraphs-win/issues/21)) ([5220517](https://github.com/reconbot/blinkengraphs-win/commit/5220517777f61877b5b53a49e7bf9e493f8cf73e))

## [1.3.0](https://github.com/reconbot/blinkengraphs-win/compare/v1.2.0...v1.3.0) (2026-11-21)


### Features

* All history range and CSV export of every stored minute ([#12](https://github.com/reconbot/blinkengraphs-win/issues/12)) ([14acf3a](https://github.com/reconbot/blinkengraphs-win/commit/14acf3a96dbd74be3ef5f645badf70d4b3cff662))


### Bug Fixes

* save recent history on quit, show the running copy on relaunch, log crashes ([#14](https://github.com/reconbot/blinkengraphs-win/issues/14)) ([70a5efe](https://github.com/reconbot/blinkengraphs-win/commit/70a5efebeddf3d7707bda24a4be96bca3813850f))

## [1.2.0](https://github.com/reconbot/blinkengraphs-win/compare/v1.1.0...v1.2.0) (2026-11-21)


### Features

* configurable history length with a disk estimate ([#11](https://github.com/reconbot/blinkengraphs-win/issues/11)) ([822c6e3](https://github.com/reconbot/blinkengraphs-win/commit/822c6e3369d6d5c3d778a185ead73e721f62500d))
* spec v1 exports (probe stats, hop trace, defaults), gateway-unmeasured Verdict; split M3/M4 ([#8](https://github.com/reconbot/blinkengraphs-win/issues/8)) ([32bcaf6](https://github.com/reconbot/blinkengraphs-win/commit/32bcaf6e1dbebef1cd604c17b8a1392bf5dfa4c4))
* themes, colors, per-Probe window and aggregate, graph aggregate from per-minute histograms ([#10](https://github.com/reconbot/blinkengraphs-win/issues/10)) ([01dba62](https://github.com/reconbot/blinkengraphs-win/commit/01dba62cb78d097481bf141f0b91d47988a3cbc6))

## [1.1.0](https://github.com/reconbot/blinkengraphs-win/compare/v1.0.0...v1.1.0) (2026-11-21)


### Features

* spec split, Probe Group tables with UDP/ports, Panel fixes from hardware testing ([#6](https://github.com/reconbot/blinkengraphs-win/issues/6)) ([606db34](https://github.com/reconbot/blinkengraphs-win/commit/606db3454d46f7ce6bdb1f845327604529fc55f0))

## [1.0.0](https://github.com/reconbot/blinkengraphs-win/compare/v0.1.0...v1.0.0) (2026-11-21)


### Features

* M0 skeleton, plan, CI and releases ([#1](https://github.com/reconbot/blinkengraphs-win/issues/1)) ([bc5a2a6](https://github.com/reconbot/blinkengraphs-win/commit/bc5a2a683dcfed5ba7be87dea4c78557aae5f7f6))
* v1.0 — Tray Icons, Probes, Panel, Taskbar Strip, History ([#2](https://github.com/reconbot/blinkengraphs-win/issues/2)) ([4e80b6e](https://github.com/reconbot/blinkengraphs-win/commit/4e80b6ec582b9207d8b6aeeb617355e08fec4166))


### Performance Improvements

* footprint budgets, SHA-pinned actions, cross-platform proposal ([#4](https://github.com/reconbot/blinkengraphs-win/issues/4)) ([f1cf4a2](https://github.com/reconbot/blinkengraphs-win/commit/f1cf4a2de91336fa30f5dff1a730fbe96b55644a))
