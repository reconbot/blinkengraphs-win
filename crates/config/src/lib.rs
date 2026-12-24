pub mod defaults;
pub mod keys;

use model::{Probe, Role, Scheme, Section, Series, Target};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

/// The config layout this build reads. A file without it, or with an older one, predates spec
/// 10.0.0's URL Probes and is replaced by the defaults, its old copy kept beside it (ADR 0037).
pub const SCHEMA: u32 = 10;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub schema: u32,
    pub surface: Surface,
    pub menu_icon: MenuIcon,
    pub appearance: Appearance,
    /// What each point of a history graph shows when it covers several samples.
    pub graph_aggregate: model::Aggregate,
    /// Keyed by the Probe's URL. Missing means `ProbeView::default()`.
    pub probe_views: BTreeMap<String, ProbeView>,
    pub diagnostics: Diagnostics,
    pub groups: Vec<ProbeGroup>,
    pub process_interval_ms: u64,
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
    #[serde(skip_serializing_if = "ProbeSettings::is_unset")]
    pub probe: ProbeSettings,
}

impl Cli {
    fn is_unset(&self) -> bool {
        self.probe.is_unset()
    }
}

/// `[cli.probe]`. Durations are written as on the command line: `500ms`, `1s`, `24h`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct ProbeSettings {
    /// Probe URLs, or bare hosts, when none are named.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub probes: Vec<String>,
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

impl ProbeSettings {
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

/// A Probe's options (spec `rules/probe.md`, Options). Each left out takes the spec's default.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Options {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Series names, such as `latency` or `busy`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graph: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meter: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interval_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
}

/// One Probe in a group: its URL and options.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Row {
    pub url: Probe,
    #[serde(flatten)]
    pub options: Options,
}

impl Row {
    pub fn new(url: Probe) -> Self {
        Row {
            url,
            options: Options::default(),
        }
    }

    /// The name the Panel shows: the label, else the URL's host, else the URL.
    pub fn label(&self) -> String {
        match &self.options.label {
            Some(l) => l.clone(),
            None if !self.url.host().is_empty() && !self.url.is_local() => self.url.host(),
            None => self.url.to_string(),
        }
    }

    pub fn enabled(&self) -> bool {
        self.options.enabled.unwrap_or(true)
    }

    fn series(&self, names: &Option<Vec<String>>, default: Vec<Series>) -> Vec<Series> {
        match names {
            Some(n) => n
                .iter()
                .filter_map(|n| Series::named(&self.url.scheme, n))
                .collect(),
            None => default,
        }
    }

    /// The series the Panel draws. No graph draws `cores` (spec `rules/probe.md`).
    pub fn graph(&self) -> Vec<Series> {
        let all = Series::of(&self.url.scheme);
        let default = match self.url.scheme {
            Scheme::Dns { .. } | Scheme::Public => vec![],
            _ => all,
        };
        let mut v = self.series(&self.options.graph, default);
        v.retain(|s| *s != Series::Cores);
        v
    }

    /// The series its Section's Meter draws.
    pub fn meter(&self) -> Vec<Series> {
        let default = if self.url.is_local() {
            Series::of(&self.url.scheme)
        } else {
            vec![]
        };
        self.series(&self.options.meter, default)
    }

    /// Time between Rounds, in a group whose interval is `group_ms`.
    pub fn interval(&self, group_ms: u64) -> Duration {
        Duration::from_millis(self.options.interval_ms.unwrap_or(group_ms).max(10))
    }

    /// `min(interval, max_timeout)` by default. A longer `timeout_ms` is clamped to
    /// `max_timeout_ms`, which also sets History's grace (ADR 0038).
    pub fn timeout(&self, group_ms: u64, max_timeout_ms: u64) -> Duration {
        let interval = self.interval(group_ms).as_millis() as u64;
        let ms = self
            .options
            .timeout_ms
            .unwrap_or(interval)
            .min(max_timeout_ms);
        Duration::from_millis(ms.max(1))
    }
}

/// One Diagnostics member: a role and the Probe that fills it (spec `rules/probe-group.md`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Member {
    pub role: Role,
    #[serde(flatten)]
    pub row: Row,
}

/// The built-in group the Verdict reads.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Diagnostics {
    pub enabled: bool,
    pub interval_ms: u64,
    /// The Followed Adapter: `auto` follows the default route, an adapter name pins it.
    pub via: String,
    pub members: Vec<Member>,
}

impl Diagnostics {
    pub fn member(&self, role: Role) -> &Member {
        self.members
            .iter()
            .find(|m| m.role == role)
            .expect("every role has a member")
    }

    pub fn member_mut(&mut self, role: Role) -> &mut Member {
        self.members
            .iter_mut()
            .find(|m| m.role == role)
            .expect("every role has a member")
    }

    /// The pinned adapter, or `None` to follow the default route.
    pub fn via(&self) -> Option<&str> {
        Some(self.via.as_str()).filter(|v| !v.is_empty() && *v != "auto")
    }

    /// One member per role in the table's order; a member whose URL contradicts its role's
    /// family takes the family when its host is a name, and the default URL otherwise.
    fn normalize(&mut self, defaults: &Diagnostics) {
        let mut out = Vec::with_capacity(defaults.members.len());
        for d in &defaults.members {
            let Some(mut m) = self.members.iter().find(|m| m.role == d.role).cloned() else {
                out.push(d.clone());
                continue;
            };
            let family = d.role.family();
            let fits = |p: &Probe| {
                p.scheme.word() == d.row.url.scheme.word()
                    && (family == model::Family::Auto || p.family() == family)
            };
            if !fits(&m.row.url) {
                if let Target::Name(_) = m.row.url.target {
                    m.row.url.family = family;
                }
                if !fits(&m.row.url) {
                    m.row.url = d.row.url.clone();
                }
            }
            out.push(m);
        }
        self.members = out;
    }
}

/// A user's Probe Group: a name, a switch, a default interval and its Probes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProbeGroup {
    pub name: String,
    pub enabled: bool,
    pub interval_ms: u64,
    #[serde(default)]
    pub probes: Vec<Row>,
}

impl ProbeGroup {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            enabled: true,
            interval_ms: 1000,
            probes: vec![],
        }
    }

    /// A group lists a URL once; loading keeps the first of any repeats.
    fn normalize(&mut self) {
        let mut seen = std::collections::HashSet::new();
        self.probes.retain(|r| seen.insert(r.url.clone()));
    }
}

/// A Probe as it runs: its URL with `via` applied, and when.
#[derive(Clone, Debug, PartialEq)]
pub struct Scheduled {
    pub probe: Probe,
    /// The Diagnostics role it fills, if any.
    pub role: Option<Role>,
    pub interval: Duration,
    pub timeout: Duration,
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
            max_ttl: d.hop_trace.max_ttl,
            full_sweep_every: std::time::Duration::from_secs(d.hop_trace.full_sweep_every_s),
        }
    }

    /// A1, A2 and A3's steps.
    pub fn archive_steps() -> [u64; 3] {
        let d = defaults::get();
        std::array::from_fn(|i| d.history.archives[i].step_s)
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
            wake_delay_s: d.history.wake_delay_s,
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
        let d = defaults::get();
        Self {
            schema: SCHEMA,
            surface: Surface::TaskbarStrip,
            menu_icon: MenuIcon::App,
            appearance: Appearance {
                mode: d.appearance,
                theme: d.theme,
                ..Default::default()
            },
            graph_aggregate: d.graph_aggregate,
            probe_views: Default::default(),
            diagnostics: d.diagnostics,
            groups: d.probe_groups,
            process_interval_ms: 1000,
            hotkey: "Ctrl+Alt+B".into(),
            history: HistoryConfig::default(),
            pause_when_idle: true,
            updates: Updates::default(),
            panel_height: None,
            cli: Cli::default(),
        }
    }
}

/// Where a loaded file came from, for the one-time notice after an upgrade.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Loaded {
    Read,
    Created,
    /// An older layout, moved to this path and replaced by the defaults.
    Reset(PathBuf),
}

#[derive(Deserialize)]
struct Head {
    schema: Option<u32>,
}

impl Config {
    /// Every row with its Diagnostics role, if any, in display order: Diagnostics first.
    pub fn rows(&self) -> impl Iterator<Item = (Option<Role>, &Row)> {
        let diag = self
            .diagnostics
            .members
            .iter()
            .filter(|_| self.diagnostics.enabled)
            .map(|m| (Some(m.role), &m.row));
        let user = self
            .groups
            .iter()
            .filter(|g| g.enabled)
            .flat_map(|g| g.probes.iter().map(|r| (None, r)));
        diag.chain(user).filter(|(_, r)| r.enabled())
    }

    /// The first row that runs as `p`, else the first with its URL on another adapter, such as
    /// a Diagnostics member's before its Followed Adapter changed.
    pub fn row(&self, p: &Probe) -> Option<&Row> {
        let via = self.diagnostics.via();
        let members = || self.diagnostics.members.iter().map(|m| &m.row);
        let own = || self.groups.iter().flat_map(|g| &g.probes);
        let bare = p.with_via(None);
        members()
            .find(|r| r.url.with_via(via) == *p)
            .or_else(|| own().find(|r| r.url == *p))
            .or_else(|| {
                members()
                    .chain(own())
                    .find(|r| r.url.with_via(None) == bare)
            })
    }

    /// What runs: one entry per URL and `via`, at the shortest interval among the groups that
    /// list it and are on (spec `rules/probe-group.md`, Shared Probes).
    pub fn scheduled(&self) -> Vec<Scheduled> {
        let max = defaults::get().max_timeout_ms;
        let mut out: Vec<Scheduled> = Vec::new();
        let mut add =
            |probe: Probe, role, interval, timeout| match out.iter_mut().find(|s| s.probe == probe)
            {
                Some(s) => {
                    s.role = s.role.or(role);
                    if interval < s.interval {
                        (s.interval, s.timeout) = (interval, timeout);
                    }
                }
                None => out.push(Scheduled {
                    probe,
                    role,
                    interval,
                    timeout,
                }),
            };
        let d = &self.diagnostics;
        if d.enabled {
            for m in d.members.iter().filter(|m| m.row.enabled()) {
                let r = &m.row;
                let probe = r.url.clone().with_via(d.via());
                add(
                    probe,
                    Some(m.role),
                    r.interval(d.interval_ms),
                    r.timeout(d.interval_ms, max),
                );
            }
        }
        for g in self.groups.iter().filter(|g| g.enabled) {
            for r in g.probes.iter().filter(|r| r.enabled()) {
                add(
                    r.url.clone(),
                    None,
                    r.interval(g.interval_ms),
                    r.timeout(g.interval_ms, max),
                );
            }
        }
        out
    }

    /// The series each Section's Meter draws, in row order.
    pub fn meter(&self, section: Section) -> Vec<(Probe, Series)> {
        self.series(section, Row::meter)
    }

    /// The series each Section's Panel graphs draw, in row order.
    pub fn graph(&self, section: Section) -> Vec<(Probe, Series)> {
        self.series(section, Row::graph)
    }

    /// Whether the Panel draws `s` for `p`; a Probe no row lists takes the defaults.
    pub fn graphs(&self, p: &Probe, s: Series) -> bool {
        match self.row(p) {
            Some(r) => r.graph().contains(&s),
            None => Row::new(p.clone()).graph().contains(&s),
        }
    }

    fn series(&self, section: Section, pick: fn(&Row) -> Vec<Series>) -> Vec<(Probe, Series)> {
        let mut out = Vec::new();
        for (role, r) in self.rows() {
            if r.url.scheme.section() != section {
                continue;
            }
            let probe = match role {
                Some(_) => r.url.clone().with_via(self.diagnostics.via()),
                None => r.url.clone(),
            };
            for s in pick(r) {
                if !out.contains(&(probe.clone(), s)) {
                    out.push((probe.clone(), s));
                }
            }
        }
        out
    }

    /// Where Sign in sends the browser: the Captive-portal member's URL, even with the member
    /// off, which a portal intercepts with its sign-in page (spec `rules/verdict.md`, Captive
    /// Portal). `None` unless it is plain web, so no other scheme reaches the shell.
    pub fn sign_in_url(&self) -> Option<String> {
        let url = &self.diagnostics.member(Role::CaptivePortal).row.url;
        matches!(url.scheme, Scheme::Http { .. }).then(|| url.to_string())
    }

    /// The Hop Trace whose hops the Path draws: the first `trace-*` member that runs (spec
    /// `rules/path.md`, Inputs).
    pub fn member_trace(&self) -> Option<Probe> {
        self.rows()
            .find(|(role, _)| matches!(role, Some(Role::TraceIp4 | Role::TraceIp6)))
            .map(|(_, r)| r.url.with_via(self.diagnostics.via()))
    }

    /// Each Hop Trace that runs, with `via` applied, and its name.
    pub fn traces(&self) -> Vec<(Probe, String)> {
        self.rows()
            .filter(|(_, r)| matches!(r.url.scheme, Scheme::Trace { .. }))
            .map(|(role, r)| {
                let p = match role {
                    Some(_) => r.url.clone().with_via(self.diagnostics.via()),
                    None => r.url.clone(),
                };
                (p, r.label())
            })
            .collect()
    }

    /// A Probe's name in the Panel: its row's label, else its host.
    pub fn probe_name(&self, p: &Probe) -> String {
        self.row(p)
            .map(Row::label)
            .unwrap_or_else(|| Row::new(p.clone()).label())
    }

    /// The Probes that draw a latency line, in config order, as Diagnostics runs its members.
    pub fn line_probes(&self) -> Vec<Probe> {
        self.rows()
            .filter(|(_, r)| {
                !r.url.is_local() && !matches!(r.url.scheme, Scheme::Dns { .. } | Scheme::Public)
            })
            .map(|(role, r)| match role {
                Some(_) => r.url.with_via(self.diagnostics.via()),
                None => r.url.clone(),
            })
            .collect()
    }

    /// `p`'s place in `line_probes`, which picks its default color, so a line keeps the color
    /// Settings shows for it whichever other lines are drawn. A configured Probe that draws no
    /// line, such as a DNS one, comes after them, each in its own slot, so its card and legend
    /// don't share a color; a Probe not configured goes last.
    pub fn line_slot(&self, p: &Probe) -> usize {
        let probes = self.line_probes();
        let same = |q: &Probe| q.with_via(None) == p.with_via(None);
        if let Some(i) = probes
            .iter()
            .position(|q| q == p)
            .or_else(|| probes.iter().position(same))
        {
            return i;
        }
        let others: Vec<Probe> = self
            .rows()
            .map(|(_, r)| r.url.clone())
            .filter(|u| {
                !u.is_local() && !probes.iter().any(|q| q.with_via(None) == u.with_via(None))
            })
            .collect();
        probes.len() + others.iter().position(same).unwrap_or(others.len())
    }

    pub fn probe_view(&self, p: &Probe) -> ProbeView {
        self.probe_views
            .get(&p.to_string())
            .copied()
            .unwrap_or_default()
    }

    fn normalize(mut self) -> Self {
        let d = defaults::get();
        self.schema = SCHEMA;
        self.diagnostics.normalize(&d.diagnostics);
        for g in &mut self.groups {
            g.normalize();
        }
        self.history.archive_days = self.history.archive_days.clamp(1, HistoryConfig::MAX_DAYS);
        let ram = d.history.raw_minutes as u64 * 60;
        for v in self.probe_views.values_mut() {
            v.window_secs = v.window_secs.clamp(1, ram.max(1));
        }
        self
    }

    pub fn parse(text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str::<Config>(text).map(Config::normalize)
    }

    /// Whether `text` is in this build's layout.
    fn current(text: &str) -> bool {
        toml::from_str::<Head>(text)
            .ok()
            .and_then(|h| h.schema)
            .is_some_and(|s| s >= SCHEMA)
    }

    pub fn to_toml(&self) -> String {
        toml::to_string_pretty(self).expect("config serializes")
    }

    /// The file's config, or the defaults if it is missing, unreadable or older; never writes.
    pub fn read(path: &Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .filter(|t| Self::current(t))
            .and_then(|t| Self::parse(&t).ok())
            .unwrap_or_default()
    }

    /// Missing file → defaults written to disk. Older layout → moved aside, defaults written.
    /// Unparseable file → defaults plus the error, file left alone.
    pub fn load(path: &Path) -> (Self, Loaded, Option<String>) {
        let fresh = |loaded| {
            let c = Self::default();
            let err = c.save(path).err().map(|e| e.to_string());
            (c, loaded, err)
        };
        match fs::read_to_string(path) {
            Ok(text) if !Self::current(&text) => {
                let old = path.with_extension("pre-10.toml");
                match fs::rename(path, &old) {
                    Ok(()) => fresh(Loaded::Reset(old)),
                    Err(e) => (Self::default(), Loaded::Read, Some(e.to_string())),
                }
            }
            Ok(text) => match Self::parse(&text) {
                Ok(c) => (c, Loaded::Read, None),
                Err(e) => (
                    Self::default(),
                    Loaded::Read,
                    Some(format!("{}: {e}", path.display())),
                ),
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => fresh(Loaded::Created),
            Err(e) => (Self::default(), Loaded::Read, Some(e.to_string())),
        }
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("toml.tmp");
        fs::write(&tmp, self.clone().normalize().to_toml())?;
        fs::rename(tmp, path)
    }
}

/// History's database. Its name carries the layout: History from before spec 10.0.0 keyed
/// series by the old Probe names, so it starts again in a new file (ADR 0037).
pub fn history_db() -> PathBuf {
    dir().join("history-10.db")
}

/// Deletes History from before spec 10.0.0, with its write-ahead log; true if there was any.
pub fn remove_old_history() -> bool {
    let mut any = false;
    for f in ["history.db", "history.db-wal", "history.db-shm"] {
        any |= fs::remove_file(dir().join(f)).is_ok();
    }
    any
}

/// `%APPDATA%\blinkengraphs` on Windows, else under `$XDG_CONFIG_HOME` or `~/.config`.
/// https://specifications.freedesktop.org/basedir-spec/latest/
pub fn dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .or_else(|| std::env::var_os("XDG_CONFIG_HOME").filter(|d| !d.is_empty()))
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_default()
        .join("blinkengraphs")
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_row_set_to_an_adapter_keeps_its_own_label() {
        let mut c = Config::default();
        let url = |u: &str| u.parse::<Probe>().unwrap();
        let mut pinned = Row::new(url("trace://1.1.1.1?via=Ethernet"));
        pinned.options.label = Some("Office line".into());
        c.groups[0].probes.push(pinned);
        assert_eq!(
            c.probe_name(&url("trace://1.1.1.1?via=Ethernet")),
            "Office line"
        );
        assert_eq!(c.probe_name(&url("trace://1.1.1.1")), "Cloudflare IPv4");
        assert_eq!(
            c.member_trace(),
            Some(url("trace://1.1.1.1")),
            "the Path reads Diagnostics' trace"
        );
        for m in &mut c.diagnostics.members {
            m.row.options.enabled = Some(false);
        }
        assert_eq!(c.member_trace(), None, "not the user's");
    }

    #[test]
    fn a_line_s_color_slot_follows_config_order_not_what_is_drawn() {
        let c = Config::default();
        let probes = c.line_probes();
        let gateway: Probe = "icmp://gateway".parse().unwrap();
        let v6: Probe = "icmp://[2606:4700:4700::1111]".parse().unwrap();
        assert_eq!(probes[0], gateway);
        assert_eq!(c.line_slot(&gateway), 0);
        let slot = c.line_slot(&v6);
        assert_eq!(probes[slot], v6);
        assert!(slot > 0);
        assert!(
            !probes
                .iter()
                .any(|p| matches!(p.scheme, Scheme::Dns { .. } | Scheme::Public))
        );
        let dns: Probe = "dns://1.1.1.1".parse().unwrap();
        let system: Probe = "dns://system".parse().unwrap();
        assert!(c.line_slot(&dns) >= probes.len());
        assert_ne!(c.line_slot(&dns), c.line_slot(&system));
        let other: Probe = "icmp://example.com".parse().unwrap();
        assert!(c.line_slot(&other) > c.line_slot(&system).max(c.line_slot(&dns)));
    }

    use super::*;

    #[test]
    fn sign_in_opens_the_captive_portal_members_url_even_when_it_is_off() {
        let mut c = Config::default();
        assert_eq!(
            c.sign_in_url().as_deref(),
            Some("http://cp.cloudflare.com/generate_204")
        );
        let m = c.diagnostics.member_mut(Role::CaptivePortal);
        m.row.url = "http://neverssl.com/".parse().unwrap();
        m.row.options.enabled = Some(false);
        assert_eq!(c.sign_in_url().as_deref(), Some("http://neverssl.com/"));
    }

    #[test]
    fn a_series_the_probe_no_longer_yields_is_dropped() {
        let mut r = Row::new("cpu://".parse().unwrap());
        r.options.meter = Some(vec!["kernel".into(), "busy".into(), "run_queue".into()]);
        assert_eq!(r.meter(), vec![Series::Metric(model::Metric::CpuBusy)]);
    }

    #[test]
    fn cores_is_on_the_cpu_meter_by_default_and_never_graphed() {
        let mut r = Row::new("cpu://".parse().unwrap());
        assert!(r.meter().contains(&Series::Cores));
        assert!(!r.graph().contains(&Series::Cores));
        r.options.graph = Some(vec!["cores".into(), "busy".into()]);
        assert_eq!(r.graph(), vec![Series::Metric(model::Metric::CpuBusy)]);
    }

    fn url(s: &str) -> Probe {
        s.parse().unwrap()
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("bg-config-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn default_round_trips() {
        let c = Config::default();
        assert_eq!(Config::parse(&c.to_toml()).unwrap(), c);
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
            .insert("icmp://1.1.1.1".into(), palette::Rgb::hex(0xabcdef));
        let text = c.to_toml();
        assert!(text.contains("\"#123456\""), "{text}");
        assert_eq!(Config::parse(&text).unwrap(), c);
    }

    #[test]
    fn load_creates_missing_file() {
        let dir = temp("missing");
        let path = dir.join("config.toml");
        let (c, loaded, err) = Config::load(&path);
        assert_eq!((loaded, err), (Loaded::Created, None));
        assert_eq!(c, Config::default());
        assert!(fs::read_to_string(&path).unwrap().contains("schema = 10"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_config_from_before_url_probes_is_moved_aside_and_replaced() {
        let dir = temp("old");
        let path = dir.join("config.toml");
        fs::create_dir_all(&dir).unwrap();
        let old = "hotkey = \"Ctrl+Q\"\n[primary]\ntarget = \"1.1.1.1\"\nprotocol = \"icmp\"\n";
        fs::write(&path, old).unwrap();
        let (c, loaded, err) = Config::load(&path);
        let aside = dir.join("config.pre-10.toml");
        assert_eq!((loaded, err), (Loaded::Reset(aside.clone()), None));
        assert_eq!(c, Config::default());
        assert_eq!(fs::read_to_string(aside).unwrap(), old);
        assert_eq!(Config::read(&path), Config::default());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn diagnostics_keeps_one_member_per_role_in_table_order() {
        let c = Config::parse(
            r#"
            schema = 10
            [diagnostics]
            enabled = true
            interval_ms = 2000
            via = "Wi-Fi"
            members = [
                { role = "direct-dns", url = "dns://9.9.9.9", label = "Quad9" },
                { role = "icmp-ip4", url = "icmp://one.one.one.one" },
                { role = "icmp-ip6", url = "icmp://1.1.1.1" },
            ]
            "#,
        )
        .unwrap();
        let d = &c.diagnostics;
        let roles: Vec<Role> = d.members.iter().map(|m| m.role).collect();
        assert_eq!(roles, Role::ALL);
        assert_eq!(d.member(Role::DirectDns).row.label(), "Quad9");
        assert_eq!(
            d.member(Role::IcmpIp4).row.url.to_string(),
            "icmp://one.one.one.one?family=ip4",
            "a name takes its role's family"
        );
        assert_eq!(
            d.member(Role::IcmpIp6).row.url,
            Config::default().diagnostics.member(Role::IcmpIp6).row.url,
            "a literal of the wrong family goes back to the default"
        );
        assert_eq!(d.via(), Some("Wi-Fi"));
    }

    #[test]
    fn a_group_lists_a_url_once() {
        let c = Config::parse(
            r#"
            schema = 10
            [[groups]]
            name = "Mine"
            enabled = true
            interval_ms = 1000
            probes = [
                { url = "TCP://Example.com:22", label = "ssh" },
                { url = "tcp://example.com:22" },
            ]
            "#,
        )
        .unwrap();
        assert_eq!(c.groups[0].probes.len(), 1);
        assert_eq!(c.groups[0].probes[0].label(), "ssh");
        assert_eq!(Config::parse(&c.to_toml()).unwrap(), c, "round-trips");
    }

    #[test]
    fn a_url_in_two_groups_runs_once_at_the_shorter_interval() {
        let mut c = Config::default();
        let mut fast = Row::new(url("icmp://1.1.1.1"));
        fast.options.interval_ms = Some(250);
        c.groups[0].probes.push(fast);
        let runs: Vec<Scheduled> = c
            .scheduled()
            .into_iter()
            .filter(|s| s.probe == url("icmp://1.1.1.1"))
            .collect();
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].role, Some(Role::IcmpIp4));
        assert_eq!(runs[0].interval, Duration::from_millis(250));
        assert_eq!(runs[0].timeout, Duration::from_millis(250));
    }

    #[test]
    fn a_pinned_adapter_is_every_member_s_via_and_a_long_timeout_is_clamped() {
        let mut c = Config::default();
        c.diagnostics.via = "Ethernet".into();
        c.diagnostics
            .member_mut(Role::Gateway)
            .row
            .options
            .timeout_ms = Some(60_000);
        let s = c.scheduled();
        let gw = s.iter().find(|s| s.role == Some(Role::Gateway)).unwrap();
        assert_eq!(gw.probe.to_string(), "icmp://gateway?via=Ethernet");
        assert_eq!(gw.timeout, Duration::from_millis(1000));
    }

    #[test]
    fn off_diagnostics_schedules_none_of_its_members() {
        let mut c = Config::default();
        c.diagnostics.enabled = false;
        assert!(c.scheduled().is_empty());
    }

    #[test]
    fn meters_draw_local_series_and_the_defaults_network_ones() {
        let c = Config::default();
        let latency: Vec<String> = c
            .meter(Section::Latency)
            .iter()
            .map(|(p, s)| format!("{p}#{}", s.name()))
            .collect();
        assert_eq!(latency, ["icmp://1.1.1.1#latency", "icmp://1.1.1.1#loss"]);
        assert!(!c.meter(Section::Cpu).is_empty());
        let cp = c.diagnostics.member(Role::CaptivePortal);
        assert!(cp.row.graph().is_empty(), "defaults.json sets graph = []");
        assert!(c.diagnostics.member(Role::SystemDns).row.graph().is_empty());
    }

    #[test]
    fn the_command_line_s_settings_survive_the_tray_saving_and_stay_out_when_unset() {
        let text = "schema = 10\n[cli.probe]\nprobes = [\"icmp://gateway\", \"https://example.com/\"]\ninterval = \"500ms\"\n";
        let c = Config::parse(text).unwrap();
        assert_eq!(c.cli.probe.interval.as_deref(), Some("500ms"));
        assert_eq!(
            c.cli.probe.probes,
            ["icmp://gateway", "https://example.com/"]
        );
        let again = Config::parse(&c.to_toml()).unwrap();
        assert_eq!(again.cli, c.cli);
        assert!(
            !Config::default().to_toml().contains("[cli"),
            "nothing written when unset"
        );
    }
}
