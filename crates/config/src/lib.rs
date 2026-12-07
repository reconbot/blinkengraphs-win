pub mod defaults;
pub mod keys;

use model::{Metric, Ping, Probe, Protocol, Readout, Section, Target};
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub surface: Surface,
    pub menu_icon: MenuIcon,
    pub appearance: Appearance,
    /// What each point of a history graph shows when it covers several samples.
    pub graph_aggregate: model::Aggregate,
    /// Keyed by the Probe's display form, e.g. "icmp 1.1.1.1". Missing means `ProbeView::default()`.
    pub probe_views: std::collections::BTreeMap<String, ProbeView>,
    pub sections: Vec<SectionConfig>,
    pub adapter: Adapter,
    pub system_interval_ms: u64,
    pub process_interval_ms: u64,
    /// Drives the Latency Meter.
    pub primary: Probe,
    pub groups: Vec<ProbeGroup>,
    pub hotkey: String,
    pub history: HistoryConfig,
    pub pause_when_idle: bool,
    pub updates: Updates,
    /// The Panel's height in points once the user has dragged it; `None` is [`PANEL_HEIGHT`].
    pub panel_height: Option<f32>,
    /// The command line's own settings; the tray keeps them but never reads them.
    #[serde(skip_serializing_if = "Cli::is_unset")]
    pub cli: Cli,
}

/// `[cli]`: defaults for command-line programs. Each is unset unless the file names it; a flag
/// overrides it, and it overrides the program's built-in default.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Cli {
    #[serde(skip_serializing_if = "PingSettings::is_unset")]
    pub ping: PingSettings,
}

impl Cli {
    fn is_unset(&self) -> bool {
        self.ping.is_unset()
    }
}

/// `[cli.ping]`. Durations are written as on the command line: `500ms`, `1s`, `24h`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct PingSettings {
    /// Targets when none are named: hosts, `gateway`, or URIs such as `tcp://host:443`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub targets: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interval: Option<String>,
    /// How much of the graph shows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window: Option<String>,
    /// `graph`, `hops` or `both`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub view: Option<String>,
    /// How far back results are kept in memory and replayed from the log.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory: Option<String>,
    /// A file to append every record to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub log: Option<String>,
    /// `csv` or `jsonl`; otherwise taken from the log's extension.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub log_format: Option<String>,
}

impl PingSettings {
    fn is_unset(&self) -> bool {
        *self == Self::default()
    }
}

/// The Panel's width in points; only its height can be dragged.
pub const PANEL_WIDTH: f32 = 460.0;
/// The Panel's default height in points, when the screen has room for it.
pub const PANEL_HEIGHT: f32 = 780.0;
/// The shortest the Panel can be dragged.
pub const PANEL_MIN_HEIGHT: f32 = 400.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Surface {
    TrayIcons,
    TaskbarStrip,
}

/// How the Panel and the Latency Meter summarize one Probe. The Verdict ignores this.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProbeView {
    pub window_secs: u64,
    pub aggregate: model::Aggregate,
}

impl ProbeView {
    /// Windows that fit in the RAM history, so every aggregate is exact.
    pub const WINDOWS: [u64; 4] = [30, 60, 300, 900];

    pub fn window_label(secs: u64) -> String {
        if secs.is_multiple_of(60) {
            format!("{} min", secs / 60)
        } else {
            format!("{secs} s")
        }
    }
}

impl Default for ProbeView {
    fn default() -> Self {
        let d = defaults::get();
        Self {
            window_secs: d.history.recent_window_s,
            aggregate: d.readout_aggregate,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    /// Light or dark for the Panel (spec `CONTEXT.md` Appearance).
    pub mode: Mode,
    /// Light or dark for the Surfaces on the taskbar. Apart from `mode` so a dark Panel doesn't
    /// draw pale colors on a light taskbar (ADR 0023).
    pub taskbar: Mode,
    /// Spec `CONTEXT.md` Theme. Configs before 5.1 called it `preset`.
    #[serde(alias = "preset")]
    pub theme: Themes,
    #[serde(flatten)]
    pub overrides: palette::Overrides,
}

/// The Light Theme and the Dark Theme; the Appearance picks which draws (spec
/// `tokens/README.md`). A config from before spec 7.0.0 names one Theme, which sets both.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(from = "ThemesFile")]
pub struct Themes {
    pub light: palette::Preset,
    pub dark: palette::Preset,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ThemesFile {
    One(palette::Preset),
    Both {
        #[serde(default)]
        light: palette::Preset,
        #[serde(default)]
        dark: palette::Preset,
    },
}

impl From<ThemesFile> for Themes {
    fn from(f: ThemesFile) -> Self {
        match f {
            ThemesFile::One(p) => Themes::both(p),
            ThemesFile::Both { light, dark } => Themes { light, dark },
        }
    }
}

impl Themes {
    pub fn both(p: palette::Preset) -> Self {
        Themes { light: p, dark: p }
    }

    pub fn get(&self, shade: palette::Shade) -> palette::Preset {
        match shade {
            palette::Shade::Light => self.light,
            palette::Shade::Dark => self.dark,
        }
    }

    pub fn get_mut(&mut self, shade: palette::Shade) -> &mut palette::Preset {
        match shade {
            palette::Shade::Light => &mut self.light,
            palette::Shade::Dark => &mut self.dark,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    #[default]
    System,
    Light,
    Dark,
}

impl Appearance {
    /// The chosen shade; with System, whatever the OS shows where this draws. For Meters that is
    /// the taskbar, which Windows lets be light while apps are dark.
    pub fn shade(&self, system: palette::Shade) -> palette::Shade {
        match self.mode {
            Mode::System => system,
            Mode::Light => palette::Shade::Light,
            Mode::Dark => palette::Shade::Dark,
        }
    }

    /// The Panel's colors.
    pub fn palette(&self, system: palette::Shade) -> palette::Palette {
        let shade = self.shade(system);
        palette::Palette::new(self.theme.get(shade), shade, &self.overrides)
    }

    /// The colors for the Strip and tray icons, drawn on a taskbar of shade `taskbar`.
    pub fn taskbar_palette(&self, taskbar: palette::Shade) -> palette::Palette {
        let shade = match self.taskbar {
            Mode::System => taskbar,
            Mode::Light => palette::Shade::Light,
            Mode::Dark => palette::Shade::Dark,
        };
        palette::Palette::new(self.theme.get(shade), shade, &self.overrides)
    }
}

/// The one notification-area icon left while the Strip is attached; it opens the Panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum MenuIcon {
    #[default]
    App,
    /// The app icon colored by the Verdict's worst Finding.
    Verdict,
    Meter(Section),
}

impl MenuIcon {
    pub fn label(self) -> &'static str {
        match self {
            MenuIcon::App => "App icon",
            MenuIcon::Verdict => "Verdict color",
            MenuIcon::Meter(s) => s.label(),
        }
    }
}

impl From<MenuIcon> for String {
    fn from(m: MenuIcon) -> String {
        match m {
            MenuIcon::App => "app".into(),
            MenuIcon::Verdict => "verdict".into(),
            MenuIcon::Meter(s) => s.label().to_lowercase(),
        }
    }
}

impl TryFrom<String> for MenuIcon {
    type Error = String;
    fn try_from(s: String) -> Result<Self, String> {
        match s.as_str() {
            "app" => Ok(MenuIcon::App),
            "verdict" => Ok(MenuIcon::Verdict),
            _ => Section::ALL
                .into_iter()
                .find(|x| x.label().eq_ignore_ascii_case(&s))
                .map(MenuIcon::Meter)
                .ok_or(format!("unknown menu icon {s:?}")),
        }
    }
}

/// Which Readouts each Surface shows for one Section. An empty list hides the Section there.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SectionConfig {
    pub section: Section,
    #[serde(default)]
    pub tray: Vec<Readout>,
    #[serde(default)]
    pub strip: Vec<Readout>,
    #[serde(default)]
    pub panel: Vec<Readout>,
    /// v1.0 fields; `normalize` converts them.
    #[serde(default, skip_serializing)]
    visible: Option<bool>,
    #[serde(default, skip_serializing)]
    meter: Option<Vec<Metric>>,
}

impl SectionConfig {
    pub fn new(section: Section, tray: &[Readout], strip: &[Readout], panel: &[Readout]) -> Self {
        Self {
            section,
            tray: tray.to_vec(),
            strip: strip.to_vec(),
            panel: panel.to_vec(),
            visible: None,
            meter: None,
        }
    }

    pub fn metrics(list: &[Readout]) -> Vec<Metric> {
        list.iter().filter_map(|r| r.metric()).collect()
    }

    /// v1.0 had one Visible switch per Section and no Panel choice; PING listed no Metrics.
    fn absorb_legacy(&mut self, default: &SectionConfig) {
        let Some(visible) = self.visible.take() else {
            return;
        };
        let meter = self.meter.take().unwrap_or_default();
        let ping = [Readout::Ping(Ping::Latency), Readout::Ping(Ping::Loss)];
        if self.section == Section::Latency {
            self.tray = ping.to_vec();
            self.strip = ping.to_vec();
        } else {
            self.tray = meter.into_iter().map(Readout::Metric).collect();
        }
        if !visible {
            self.tray.clear();
            self.strip.clear();
        }
        self.panel = default.panel.clone();
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Adapter {
    FollowDefaultRoute,
    Pinned(String),
}

/// A named table of Targets and what to measure on each, with one interval per collection.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProbeGroup {
    pub name: String,
    pub enabled: bool,
    #[serde(default)]
    pub targets: Vec<TargetRow>,
    #[serde(default = "second")]
    pub latency_ms: u64,
    #[serde(default = "second")]
    pub dns_ms: u64,
    #[serde(default = "second")]
    pub trace_ms: u64,
    /// v1.0 layout, folded into `targets` on load.
    #[serde(default, skip_serializing)]
    interval_ms: Option<u64>,
    #[serde(default, skip_serializing)]
    probes: Vec<Probe>,
    #[serde(default, skip_serializing)]
    traces: Vec<Probe>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TargetRow {
    pub target: Target,
    #[serde(default)]
    pub icmp: bool,
    /// Port, when a TCP handshake is measured.
    #[serde(default)]
    pub tcp: Option<u16>,
    /// Port, when a UDP datagram is measured.
    #[serde(default)]
    pub udp: Option<u16>,
    #[serde(default)]
    pub dns: bool,
    /// A `HEAD` of `https://<target>/` (spec `rules/probe-group.md`, The HTTPS Probe).
    #[serde(default)]
    pub https: bool,
    #[serde(default)]
    pub trace: bool,
    /// Names the Target in the Panel, such as "Cloudflare IPv4".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

fn second() -> u64 {
    1000
}

impl TargetRow {
    pub fn new(target: Target) -> Self {
        Self {
            target,
            icmp: false,
            tcp: None,
            udp: None,
            dns: false,
            https: false,
            trace: false,
            label: None,
        }
    }

    fn set(&mut self, p: Protocol) {
        match p {
            Protocol::Icmp => self.icmp = true,
            Protocol::Tcp(port) => self.tcp = Some(port),
            Protocol::Udp(port) => self.udp = Some(port),
            Protocol::Dns => self.dns = true,
            Protocol::Https => self.https = true,
        }
    }

    /// The row's name in the Panel: its label, else its Target.
    pub fn name(&self) -> String {
        self.label
            .clone()
            .unwrap_or_else(|| self.target.to_string())
    }
}

/// Spec `rules/probe-group.md`, Normalizing: canonical Target text, one row per Target, and no
/// Probe that can't work. Run on load and before save, so a hand-edited or older config can't
/// measure a Target twice.
pub fn normalize_targets(rows: &[TargetRow]) -> Vec<TargetRow> {
    let mut out: Vec<TargetRow> = Vec::new();
    for r in rows {
        let target = Target::from(r.target.to_string().trim().to_lowercase());
        let Some(first) = out.iter_mut().find(|o| o.target == target) else {
            out.push(TargetRow {
                target,
                ..r.clone()
            });
            continue;
        };
        first.icmp |= r.icmp;
        first.dns |= r.dns;
        first.https |= r.https;
        first.trace |= r.trace;
        first.tcp = first.tcp.or(r.tcp);
        first.udp = first.udp.or(r.udp);
        first.label = first.label.clone().or_else(|| r.label.clone());
    }
    for r in &mut out {
        match r.target {
            // No address: DNS only.
            Target::SystemResolver => {
                (r.icmp, r.https, r.trace, r.tcp, r.udp) = (false, false, false, None, None);
            }
            // A home router's certificate can't be checked: every request would fail.
            Target::Gateway => r.https = false,
            Target::Addr(_) | Target::Name(_) => {}
        }
    }
    out
}

impl ProbeGroup {
    pub fn new(name: impl Into<String>, targets: Vec<TargetRow>) -> Self {
        Self {
            name: name.into(),
            enabled: true,
            targets,
            latency_ms: 1000,
            dns_ms: 1000,
            trace_ms: 1000,
            interval_ms: None,
            probes: vec![],
            traces: vec![],
        }
    }

    fn probe(t: &TargetRow, protocol: Protocol) -> Probe {
        Probe {
            target: t.target.clone(),
            protocol,
        }
    }

    /// ICMP, TCP, UDP and HTTPS Probes: the collection that runs every `latency_ms`.
    pub fn latency_probes(&self) -> Vec<Probe> {
        self.targets
            .iter()
            .flat_map(|t| {
                let icmp = t.icmp.then(|| Self::probe(t, Protocol::Icmp));
                let tcp = t.tcp.map(|port| Self::probe(t, Protocol::Tcp(port)));
                let udp = t.udp.map(|port| Self::probe(t, Protocol::Udp(port)));
                let https = t.https.then(|| Self::probe(t, Protocol::Https));
                [icmp, tcp, udp, https].into_iter().flatten()
            })
            .collect()
    }

    pub fn dns_probes(&self) -> Vec<Probe> {
        self.targets
            .iter()
            .filter(|t| t.dns)
            .map(|t| Self::probe(t, Protocol::Dns))
            .collect()
    }

    /// ICMP Hop Traces; TCP traces stay experimental (ADR 0006).
    pub fn traces(&self) -> Vec<Probe> {
        self.targets
            .iter()
            .filter(|t| t.trace)
            .map(|t| Self::probe(t, Protocol::Icmp))
            .collect()
    }

    fn row(&mut self, target: &Target) -> &mut TargetRow {
        if let Some(i) = self.targets.iter().position(|r| &r.target == target) {
            return &mut self.targets[i];
        }
        self.targets.push(TargetRow::new(target.clone()));
        self.targets.last_mut().unwrap()
    }

    fn is_legacy(&self) -> bool {
        self.targets.is_empty() && (!self.probes.is_empty() || !self.traces.is_empty())
    }

    /// Folds v1.0 `probes`/`traces` into rows; intervals become the group's old interval.
    fn absorb_legacy(&mut self, from: &ProbeGroup) {
        let ms = from.interval_ms.unwrap_or(1000);
        for p in &from.probes {
            self.row(&p.target).set(p.protocol);
            if p.protocol == Protocol::Dns {
                self.dns_ms = ms;
            } else {
                self.latency_ms = ms;
            }
        }
        for t in &from.traces {
            self.row(&t.target).trace = true;
            self.trace_ms = ms;
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HistoryConfig {
    /// How many days the All range keeps: A3's Rows (spec `rules/history.md`, Archives).
    pub archive_days: u32,
}

/// Checking GitHub for a newer release (ADR 0028).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Updates {
    /// The tray checks once a day.
    pub check: bool,
    /// Offer prereleases too: a build of each push to `main` (ADR 0027).
    pub prereleases: bool,
}

impl Default for Updates {
    fn default() -> Self {
        Self {
            check: true,
            prereleases: false,
        }
    }
}

impl HistoryConfig {
    pub const MAX_DAYS: u32 = 365;
}

impl Config {
    /// The Panel's height in points: the dragged one, or the default, never taller than
    /// `room` (the screen's height less the taskbar's) nor shorter than the minimum.
    pub fn panel_height(&self, room: f32) -> f32 {
        self.panel_height
            .unwrap_or(PANEL_HEIGHT)
            .min(room)
            .max(PANEL_MIN_HEIGHT)
    }

    /// What every Probe Group shares, from the merged defaults.
    pub fn probe_limits(&self) -> probe::Limits {
        let d = defaults::get();
        probe::Limits {
            max_timeout: std::time::Duration::from_millis(d.max_timeout_ms),
            dns_query_name: d.dns_query_name,
            max_ttl: d.hop_trace.max_ttl,
            full_sweep_every: std::time::Duration::from_secs(d.hop_trace.full_sweep_every_s),
        }
    }

    /// What History keeps: the user's retention, the spec's windows.
    pub fn history_limits(&self) -> history::Limits {
        let d = defaults::get();
        let a = |i: usize| (d.history.archives[i].step_s, d.history.archives[i].rows);
        history::Limits {
            raw_s: d.history.raw_minutes as u64 * 60,
            archives: [a(0), a(1), (a(2).0, self.history.archive_days as u64)],
            hop_window: d.hop_trace.hop_window,
            recent_window_s: d.history.recent_window_s,
            grace_s: history::archive::grace_s(d.max_timeout_ms),
            settle_s: d.history.settle_s,
        }
    }
}

impl Default for HistoryConfig {
    fn default() -> Self {
        let h = defaults::get().history;
        Self {
            archive_days: h.archives[2].rows as u32,
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        use Metric::*;
        let m = |list: &[Metric]| {
            list.iter()
                .copied()
                .map(Readout::Metric)
                .collect::<Vec<_>>()
        };
        let all = |list: &[Metric]| {
            let r = m(list);
            SectionConfig::new(list[0].section(), &r, &r, &r)
        };
        let ping = [Readout::Ping(Ping::Latency), Readout::Ping(Ping::Loss)];
        let d = defaults::get();
        let g = d.probe_group;
        let mut group = ProbeGroup::new(g.name, g.targets);
        group.latency_ms = g.latency_ms;
        group.dns_ms = g.dns_ms;
        group.trace_ms = g.trace_ms;
        Self {
            surface: Surface::TaskbarStrip,
            menu_icon: MenuIcon::App,
            appearance: Appearance {
                mode: d.appearance,
                theme: d.theme,
                ..Default::default()
            },
            graph_aggregate: d.graph_aggregate,
            probe_views: Default::default(),
            sections: vec![
                all(&[CpuBusy]),
                all(&[MemCommit]),
                all(&[NetDown, NetUp]),
                SectionConfig::new(Section::Disk, &m(&[DiskBusy]), &[], &m(&[DiskBusy])),
                SectionConfig::new(Section::Latency, &ping, &ping, &ping),
            ],
            adapter: Adapter::FollowDefaultRoute,
            system_interval_ms: d.system_interval_ms,
            process_interval_ms: 1000,
            primary: d.primary,
            groups: vec![group],
            hotkey: "Ctrl+Alt+B".into(),
            history: HistoryConfig::default(),
            pause_when_idle: true,
            updates: Updates::default(),
            panel_height: None,
            cli: Cli::default(),
        }
    }
}

impl Config {
    pub fn section(&self, s: Section) -> &SectionConfig {
        self.sections
            .iter()
            .find(|c| c.section == s)
            .expect("every Section configured")
    }

    /// A Probe's name in the Panel: its protocol and its row's label, else its Target, such as
    /// `https Cloudflare IPv4` (spec `rules/probe-group.md`).
    pub fn probe_name(&self, p: &Probe) -> String {
        let label = self
            .groups
            .iter()
            .flat_map(|g| &g.targets)
            .find(|r| r.target == p.target)
            .and_then(|r| r.label.as_deref());
        match label {
            Some(l) => format!("{} {l}", p.protocol),
            None => p.to_string(),
        }
    }

    pub fn probe_view(&self, p: &Probe) -> ProbeView {
        self.probe_views
            .get(&p.to_string())
            .copied()
            .unwrap_or_default()
    }

    pub fn section_mut(&mut self, s: Section) -> &mut SectionConfig {
        self.sections
            .iter_mut()
            .find(|c| c.section == s)
            .expect("every Section configured")
    }

    /// Restores Sections a hand-edited file dropped, so `section()` never panics.
    fn normalize(mut self) -> Self {
        // v1.0 wrote its default to every config; move unchanged ones to the new default.
        if self.hotkey == "Ctrl+Shift+Alt+M" {
            self.hotkey = Config::default().hotkey;
        }
        // v1.0 kept one free-form list per group; merge those into a single Default group.
        if !self.groups.is_empty() && self.groups.iter().all(ProbeGroup::is_legacy) {
            let mut merged = ProbeGroup::new("Default", vec![]);
            merged.enabled = self.groups.iter().any(|g| g.enabled);
            for g in &self.groups {
                merged.absorb_legacy(g);
            }
            self.groups = vec![merged];
        }
        for g in &mut self.groups {
            g.targets = normalize_targets(&g.targets);
        }
        self.history.archive_days = self.history.archive_days.clamp(1, HistoryConfig::MAX_DAYS);
        let ram = defaults::get().history.raw_minutes as u64 * 60;
        for v in self.probe_views.values_mut() {
            v.window_secs = v.window_secs.clamp(1, ram.max(1));
        }
        let defaults = Config::default();
        for d in defaults.sections {
            match self.sections.iter_mut().find(|c| c.section == d.section) {
                Some(c) => c.absorb_legacy(&d),
                None => self.sections.push(d),
            }
        }
        for c in &mut self.sections {
            let section = c.section;
            for list in [&mut c.tray, &mut c.strip, &mut c.panel] {
                list.retain(|r| r.section() == section);
            }
        }
        self.sections
            .sort_by_key(|c| Section::ALL.iter().position(|s| *s == c.section));
        self
    }

    pub fn parse(text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str::<Config>(text).map(Config::normalize)
    }

    pub fn to_toml(&self) -> String {
        toml::to_string_pretty(self).expect("config serializes")
    }

    /// The file's config, or the defaults if it is missing or unreadable; never writes.
    pub fn read(path: &Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|t| Self::parse(&t).ok())
            .unwrap_or_default()
    }

    /// Missing file → defaults written to disk. Unparseable file → defaults plus the error, file left alone.
    pub fn load(path: &Path) -> (Self, Option<String>) {
        match fs::read_to_string(path) {
            Ok(text) => match Self::parse(&text) {
                Ok(c) => (c, None),
                Err(e) => (Self::default(), Some(format!("{}: {e}", path.display()))),
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let c = Self::default();
                let err = c.save(path).err().map(|e| e.to_string());
                (c, err)
            }
            Err(e) => (Self::default(), Some(e.to_string())),
        }
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("toml.tmp");
        let mut c = self.clone();
        for g in &mut c.groups {
            g.targets = normalize_targets(&g.targets);
        }
        fs::write(&tmp, c.to_toml())?;
        fs::rename(tmp, path)
    }
}

pub fn dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_default()
        .join("blinkengraphs")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{IpAddr, Ipv4Addr};

    const CLOUDFLARE: Target = Target::Addr(IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)));

    fn probe(protocol: Protocol, target: Target) -> Probe {
        Probe { target, protocol }
    }

    #[test]
    fn default_round_trips() {
        let c = Config::default();
        assert_eq!(Config::parse(&c.to_toml()).unwrap(), c);
    }

    #[test]
    fn loading_merges_rows_of_one_target_and_drops_gateway_https() {
        let text = r#"
            [[groups]]
            name = "Default"
            enabled = true
            targets = [
                { target = "gateway", icmp = true, https = true },
                { target = " 1.1.1.1 ", icmp = true },
                { target = "1.1.1.1", https = true, label = "Cloudflare IPv4" },
            ]
        "#;
        let c = Config::parse(text).unwrap();
        let rows = &c.groups[0].targets;
        assert_eq!(rows.len(), 2);
        assert!(rows[0].icmp && !rows[0].https, "gateway sends no HTTPS");
        assert!(rows[1].icmp && rows[1].https);
        assert_eq!(rows[1].name(), "Cloudflare IPv4");
    }

    #[test]
    fn targets_are_readable() {
        let toml = Config::default().to_toml();
        assert!(toml.contains(r#"target = "1.1.1.1""#), "{toml}");
        assert!(toml.contains(r#"target = "gateway""#));
        assert!(toml.contains("https = true"));
        assert!(toml.contains(r#"label = "Cloudflare IPv4""#));
        assert!(
            !toml.contains("probes ="),
            "legacy fields are never written"
        );
    }

    #[test]
    fn v1_groups_merge_into_one_default_group() {
        let legacy = r#"
            [[groups]]
            name = "Reachability"
            enabled = true
            interval_ms = 2000
            probes = [{ target = "gateway", protocol = "icmp" }, { target = "1.1.1.1", protocol = "tcp:443" }]
            traces = []

            [[groups]]
            name = "DNS"
            enabled = true
            interval_ms = 1000
            probes = [{ target = "system-dns", protocol = "dns" }]
            traces = []

            [[groups]]
            name = "Hop Trace"
            enabled = true
            interval_ms = 5000
            probes = []
            traces = [{ target = "1.1.1.1", protocol = "icmp" }]
        "#;
        let c = Config::parse(legacy).unwrap();
        assert_eq!(c.groups.len(), 1);
        let g = &c.groups[0];
        assert_eq!(
            (g.name.as_str(), g.latency_ms, g.dns_ms, g.trace_ms),
            ("Default", 2000, 1000, 5000)
        );
        let cf = g.targets.iter().find(|r| r.target == CLOUDFLARE).unwrap();
        assert_eq!((cf.tcp, cf.trace, cf.icmp), (Some(443), true, false));
        assert!(
            g.targets
                .iter()
                .any(|r| r.target == Target::SystemResolver && r.dns)
        );
        assert_eq!(
            Config::parse(&c.to_toml()).unwrap(),
            c,
            "migrated config round-trips"
        );
    }

    #[test]
    fn group_collections_split_by_kind() {
        let g = &Config::default().groups[0];
        assert!(
            g.latency_probes()
                .iter()
                .all(|p| p.protocol != Protocol::Dns)
        );
        assert!(g.dns_probes().iter().all(|p| p.protocol == Protocol::Dns));
        let cloudflare_v6 = Target::Addr("2606:4700:4700::1111".parse().unwrap());
        assert_eq!(
            g.traces(),
            vec![
                probe(Protocol::Icmp, CLOUDFLARE),
                probe(Protocol::Icmp, cloudflare_v6)
            ]
        );
    }

    #[test]
    fn v1_sections_become_readout_lists() {
        let c = Config::parse(
            r#"
            [[sections]]
            section = "Cpu"
            visible = true
            meter = ["CpuTotal", "CpuKernel"]
            strip = ["CpuTotal"]
            [[sections]]
            section = "Disk"
            visible = false
            meter = ["DiskActive"]
            strip = ["DiskActive"]
            [[sections]]
            section = "Latency"
            visible = true
            meter = []
            strip = []
            "#,
        )
        .unwrap();
        let cpu = c.section(Section::Cpu);
        let ids = |l: &[Readout]| l.iter().map(|r| r.label()).collect::<Vec<_>>();
        // Saved before spec 6.0.0 renamed them: CpuTotal is CpuBusy, DiskActive is DiskBusy.
        assert_eq!(ids(&cpu.tray), ["Busy", "Kernel"]);
        assert_eq!(ids(&cpu.strip), ["Busy"]);
        assert_eq!(ids(&cpu.panel), ["Busy"]);
        let disk = c.section(Section::Disk);
        assert!(disk.tray.is_empty() && disk.strip.is_empty());
        assert_eq!(ids(&disk.panel), ["Busy"]);
        let ping = c.section(Section::Latency);
        assert_eq!(ids(&ping.strip), ["Latency", "Loss"]);
        assert_eq!(Config::parse(&c.to_toml()).unwrap(), c, "round-trips");
    }

    #[test]
    fn menu_icon_is_a_word_in_toml() {
        for m in [
            MenuIcon::App,
            MenuIcon::Verdict,
            MenuIcon::Meter(Section::Network),
        ] {
            let c = Config {
                menu_icon: m,
                ..Config::default()
            };
            let text = c.to_toml();
            assert!(text.contains(&format!("menu_icon = \"{}\"", String::from(m))));
            assert_eq!(Config::parse(&text).unwrap().menu_icon, m);
        }
    }

    #[test]
    fn default_strip_is_cpu_mem_net_ping() {
        let c = Config::default();
        assert_eq!(c.surface, Surface::TaskbarStrip);
        let on: Vec<_> = Section::ALL
            .into_iter()
            .filter(|s| !c.section(*s).strip.is_empty())
            .collect();
        assert_eq!(
            on,
            [
                Section::Cpu,
                Section::Memory,
                Section::Network,
                Section::Latency
            ]
        );
    }

    #[test]
    fn a_light_theme_and_a_dark_theme_follow_the_appearance() {
        let a: Appearance = toml::from_str(
            "mode = \"system\"\ntheme = { light = \"catppuccin-latte\", dark = \"dracula\" }",
        )
        .unwrap();
        assert_eq!(
            a.palette(palette::Shade::Light),
            palette::Palette::new(
                palette::Preset::CatppuccinLatte,
                palette::Shade::Light,
                &Default::default()
            )
        );
        assert_eq!(
            a.palette(palette::Shade::Dark),
            palette::Palette::new(
                palette::Preset::Dracula,
                palette::Shade::Dark,
                &Default::default()
            )
        );
        assert_eq!(
            a.taskbar_palette(palette::Shade::Light).shade,
            palette::Shade::Light
        );
    }

    #[test]
    fn the_command_line_s_settings_survive_the_tray_saving_and_stay_out_when_unset() {
        let text =
            "[cli.ping]\ntargets = [\"gateway\", \"https://example.com\"]\ninterval = \"500ms\"\n";
        let c = Config::parse(text).unwrap();
        assert_eq!(c.cli.ping.interval.as_deref(), Some("500ms"));
        assert_eq!(c.cli.ping.targets, ["gateway", "https://example.com"]);
        let again = Config::parse(&c.to_toml()).unwrap();
        assert_eq!(again.cli, c.cli);
        assert!(
            !Config::default().to_toml().contains("[cli"),
            "nothing written when unset"
        );
    }

    #[test]
    fn a_config_naming_one_theme_sets_both() {
        for old in ["theme = \"gruvbox\"", "preset = \"gruvbox\""] {
            let a: Appearance = toml::from_str(old).unwrap();
            assert_eq!(a.theme, Themes::both(palette::Preset::Gruvbox), "{old}");
        }
        let a: Appearance = toml::from_str("theme = \"nord\"").unwrap();
        assert_eq!(
            a.theme,
            Themes::default(),
            "a removed Theme draws blinkengraphs"
        );
        let saved = toml::to_string(&a).unwrap();
        assert!(
            saved.contains("[theme]") || saved.contains("theme = {"),
            "{saved}"
        );
    }

    #[test]
    fn a_chosen_theme_overrides_what_the_os_shows() {
        use palette::Shade::{Dark, Light};
        let mut a = Appearance::default();
        assert_eq!((a.shade(Light), a.shade(Dark)), (Light, Dark));
        a.mode = Mode::Dark;
        assert_eq!(a.shade(Light), Dark);
        a.mode = Mode::Light;
        assert_eq!(a.shade(Dark), Light);
    }

    #[test]
    fn the_taskbar_follows_its_own_shade_while_the_panel_is_dark() {
        use palette::Shade::{Dark, Light};
        let mut a = Config::default().appearance;
        assert_eq!(a.palette(Light).shade, Dark);
        assert_eq!(a.taskbar_palette(Light).shade, Light);
        assert_eq!(a.taskbar_palette(Dark).shade, Dark);
        a.taskbar = Mode::Dark;
        assert_eq!(a.taskbar_palette(Light).shade, Dark);
        a.taskbar = Mode::Light;
        assert_eq!(a.taskbar_palette(Dark).shade, Light);
    }

    #[test]
    fn a_config_saved_before_the_taskbar_theme_follows_the_taskbar() {
        let c = Config::parse("[appearance]\nmode = \"dark\"\n").unwrap();
        assert_eq!(c.appearance.mode, Mode::Dark);
        assert_eq!(c.appearance.taskbar, Mode::System);
    }

    #[test]
    fn the_panel_keeps_a_dragged_height_within_the_screen() {
        let mut c = Config::default();
        assert_eq!(c.panel_height(2000.0), PANEL_HEIGHT);
        assert_eq!(c.panel_height(600.0), 600.0, "never taller than the screen");
        c.panel_height = Some(900.0);
        assert_eq!(c.panel_height(2000.0), 900.0);
        c.panel_height = Some(100.0);
        assert_eq!(c.panel_height(2000.0), PANEL_MIN_HEIGHT);
        let text = Config {
            panel_height: Some(812.0),
            ..Config::default()
        }
        .to_toml();
        assert_eq!(Config::parse(&text).unwrap().panel_height, Some(812.0));
        assert_eq!(Config::parse("").unwrap().panel_height, None);
    }

    #[test]
    fn appearance_round_trips() {
        let mut c = Config::default();
        c.appearance.mode = Mode::Light;
        c.appearance.taskbar = Mode::Dark;
        c.appearance.theme = Themes::both(palette::Preset::ColorBlind);
        c.appearance
            .overrides
            .sections
            .insert(Section::Cpu, palette::Rgb::hex(0x123456));
        c.appearance
            .overrides
            .probes
            .insert("icmp 1.1.1.1".into(), palette::Rgb::hex(0xabcdef));
        let text = c.to_toml();
        assert!(text.contains("\"#123456\""), "{text}");
        assert_eq!(Config::parse(&text).unwrap(), c);
    }

    #[test]
    fn partial_file_keeps_defaults() {
        let c = Config::parse("surface = \"taskbar-strip\"\nsections = []").unwrap();
        assert_eq!(c.surface, Surface::TaskbarStrip);
        assert_eq!(c.sections.len(), Section::ALL.len());
        assert_eq!(c.groups, Config::default().groups);
    }

    #[test]
    fn hostname_target() {
        let c = Config::parse("[primary]\ntarget = \"vpn.example.com\"\nprotocol = \"tcp:443\"")
            .unwrap();
        assert_eq!(c.primary.target, Target::Name("vpn.example.com".into()));
    }

    #[test]
    fn load_creates_missing_file() {
        let dir = std::env::temp_dir().join(format!("bg-config-{}", std::process::id()));
        let path = dir.join("config.toml");
        let (c, err) = Config::load(&path);
        assert!(err.is_none());
        assert_eq!(c, Config::default());
        assert!(path.exists());
        fs::remove_dir_all(dir).unwrap();
    }
}
