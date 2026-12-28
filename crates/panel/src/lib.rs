mod settings;
pub mod theme;
mod updates;

use config::Config;
use egui::{Align, Color32, Layout, RichText, Ui, vec2};
use egui_plot::{Line, Plot, PlotPoints};
use history::{GraphPoint as Point, History, Key, Reading, State};
use model::{Link, LinkId, Metric, Probe, ProcessRow, Scheme, Section, Series, Unit};
use theme::{accent, card, card_edged, severity_color};
use verdict::{Finding, Severity, bytes, path};

pub struct View<'a> {
    pub history: &'a History,
    /// Most severe first; empty while Diagnostics is off.
    pub findings: &'a [Finding],
    /// Each rule as the Verdict checked it; the banner unfolds it.
    pub walk: &'a [verdict::Step],
    /// Diagnostics' Path; `None` without one (spec `rules/path.md`, Inputs).
    pub path: Option<&'a path::Path>,
    /// Diagnostics is off: there is no Verdict (spec `rules/probe-group.md`, Off).
    pub diagnostics_off: bool,
    pub processes: &'a [ProcessRow],
    /// The newest Episodes, newest first (spec `rules/episodes.md`).
    pub episodes: &'a [verdict::Episode],
    pub adapters: &'a [String],
    /// The Links being measured now.
    pub links: &'a [Link],
    /// The Public Address, IPv4 then IPv6; `None` before the first lookup.
    pub public: Option<&'a [probe::public::Reading; 2]>,
    pub now: u64,
    pub elevated: bool,
    pub config_error: Option<&'a str>,
    /// Said once after the config was replaced, such as on an upgrade.
    /// Status of the last history export.
    pub notice: Option<&'a str>,
    /// A newer release the tray found, and what installing it is doing (ADR 0028).
    pub update: Option<&'a update::Offer>,
    /// Where a check or an install started here stands.
    pub update_step: &'a update::Step,
    /// When the last check was, Unix seconds; 0 before the first.
    pub update_checked: u64,
    /// Updates turned off by policy: Settings → Updates is locked (ADR 0029).
    pub updates_managed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    ConfigChanged,
    /// Write all stored history to a CSV file.
    ExportHistory,
    /// Forget all recorded history; the user confirmed it.
    ClearHistory,
    /// Ask GitHub for the newest release, and offer it.
    CheckUpdate,
    /// Download, check and install the offered release; the user clicked Update.
    InstallUpdate,
    /// Stop the download; the user clicked Cancel.
    CancelUpdate,
    /// Open the offered release's page.
    ReleaseNotes,
    /// Open Windows Settings' Startup apps page.
    StartupApps,
    /// Look up the Public Address again now.
    RefreshPublic,
    /// Open the Captive-portal member's URL in the browser, where the portal shows its
    /// sign-in page (spec `rules/verdict.md`, Captive Portal).
    SignIn,
    Quit,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub enum Tab {
    #[default]
    Overview,
    System,
    Network,
    Settings,
}

impl Tab {
    fn index(self) -> usize {
        self as usize
    }
}

/// What a click on the Strip or a tray icon, or the hotkey, does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Click {
    /// Show the Panel on the tab it was closed on.
    Reopen,
    GoToOverview,
    Close,
}

/// Closed, the Panel reopens where it was; open elsewhere, it goes to Overview; open on
/// Overview, it closes.
pub fn click(visible: bool, tab: Tab) -> Click {
    match (visible, tab) {
        (false, _) => Click::Reopen,
        (true, Tab::Overview) => Click::Close,
        (true, _) => Click::GoToOverview,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Range {
    Min1,
    Min15,
    Hour,
    Day,
    Week,
    /// From the oldest daily Row to now.
    All,
}

impl Range {
    const ALL: [Range; 6] = [
        Range::Min1,
        Range::Min15,
        Range::Hour,
        Range::Day,
        Range::Week,
        Range::All,
    ];

    fn secs(self, h: &History, now: u64) -> u64 {
        match self {
            Range::Min1 => 60,
            Range::Min15 => 900,
            Range::Hour => 3600,
            Range::Day => 86_400,
            Range::Week => 604_800,
            Range::All => h.oldest().map_or(60, |t| now.saturating_sub(t).max(60)),
        }
    }

    fn history(self) -> history::Range {
        match self {
            Range::Min1 => history::Range::Min1,
            Range::Min15 => history::Range::Min15,
            Range::Hour => history::Range::Hour,
            Range::Day => history::Range::Day,
            Range::Week => history::Range::Week,
            Range::All => history::Range::All,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Range::Min1 => "1m",
            Range::Min15 => "15m",
            Range::Hour => "1h",
            Range::Day => "24h",
            Range::Week => "7d",
            Range::All => "All",
        }
    }
}

pub struct Panel {
    pub tab: Tab,
    pub range: Range,
    pub sort: ProcessSort,
    scroll_to_top: bool,
    graph_aggregate: model::Aggregate,
    /// One Link to graph, or every Link (`None`, the default: spec `rules/history.md`).
    pub link: Option<LinkId>,
    /// The Theme hovered in Settings this frame, which the taskbar draws too.
    pub previewing: Option<palette::Preset>,
    /// Stays open when another window takes focus; the pin in the corner toggles it.
    pub pinned: bool,
    /// The Verdict's rule walk is unfolded under it.
    pub walk_open: bool,
    /// The change log is unfolded in the Overview's update offer.
    pub notes_open: bool,
    /// What a rule clicked in the walk reads, flashed where its tab shows it.
    focus: Option<Focus>,
    /// Each tab's whole height in points as last drawn, by [`Tab::index`]; 0 until drawn.
    fit: [f32; 4],
}

/// How long the data of a rule clicked in the walk stays lit.
const FLASH_S: f64 = 1.5;

struct Focus {
    reads: Vec<verdict::Source>,
    at: f64,
    /// Scrolled to the first thing lit; drawing takes `&self`, so a Cell.
    scrolled: std::cell::Cell<bool>,
}

/// Impact ranks by CPU, memory and disk together, each as a share of the busiest process listed.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ProcessSort {
    #[default]
    Impact,
    Cpu,
    Memory,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            tab: Tab::Overview,
            range: Range::Min1,
            sort: ProcessSort::Impact,
            scroll_to_top: false,
            graph_aggregate: config::defaults::get().graph_aggregate,
            link: None,
            previewing: None,
            pinned: false,
            walk_open: false,
            notes_open: false,
            focus: None,
            fit: [0.0; 4],
        }
    }
}

impl Panel {
    /// Clicking the open tab again scrolls it to the top.
    pub fn select(&mut self, tab: Tab) {
        self.scroll_to_top = self.tab == tab;
        self.tab = tab;
    }

    /// The height the open tab needs to show all of itself, header and margins included, as
    /// last drawn; `None` before it is drawn. The window is no taller than this, so a short
    /// tab doesn't end in empty space.
    pub fn fit_height(&self) -> Option<f32> {
        Some(self.fit[self.tab.index()]).filter(|h| *h > 0.0)
    }

    pub fn show(&mut self, ui: &mut Ui, view: &View, config: &mut Config) -> Vec<Action> {
        let mut actions = Vec::new();
        let preview = theme::take_preview(ui.ctx());
        self.previewing = preview.map(|(p, _)| p);
        match preview {
            Some((p, shade)) => {
                let mut a = config.appearance.clone();
                a.theme = config::Themes::both(p);
                a.mode = match shade {
                    palette::Shade::Light => config::Mode::Light,
                    palette::Shade::Dark => config::Mode::Dark,
                };
                theme::apply_preview(ui.ctx(), &config.appearance, &a);
            }
            None => theme::apply(ui.ctx(), &config.appearance),
        }
        self.graph_aggregate = config.graph_aggregate;
        egui::CentralPanel::default()
            .frame(theme::window_frame())
            .show(ui, |ui| {
                self.header(ui, view, &mut actions);
                ui.add_space(8.0);
                // egui's default bar floats over the content's right edge, covering it.
                ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
                let mut scroll = egui::ScrollArea::vertical()
                    .id_salt(self.tab)
                    .auto_shrink(false);
                if std::mem::take(&mut self.scroll_to_top) {
                    scroll = scroll.vertical_scroll_offset(0.0);
                }
                let tab = self.tab;
                let out = scroll.show(ui, |ui| {
                    self.walk(ui, view);
                    if self.tab == Tab::Overview {
                        let mut asked = settings::Asked::default();
                        updates::notice(ui, view, &mut self.notes_open, &mut asked);
                        asked.updates(&mut actions);
                    }
                    self.graph_picker(ui, view);
                    self.tab_content(ui, view, config, &mut actions)
                });
                // A click on a card switches the tab mid-frame; that height belongs to the old one.
                if tab == self.tab {
                    let above = out.inner_rect.top() - ui.ctx().content_rect().top();
                    let below = theme::window_frame().total_margin().bottom;
                    self.fit[tab.index()] = (above + out.content_size.y + below).ceil();
                }
                theme::glow_text(ui);
            });
        actions
    }

    fn tab_content(
        &mut self,
        ui: &mut Ui,
        view: &View,
        config: &mut Config,
        actions: &mut Vec<Action>,
    ) {
        match self.tab {
            Tab::Overview => self.overview(ui, view, config),
            Tab::System => self.system(ui, view, config),
            Tab::Network => self.network(ui, view, config, actions),
            Tab::Settings => {
                let mut asked = settings::Asked::default();
                if settings::show(ui, config, view, &mut asked) {
                    actions.push(Action::ConfigChanged);
                }
                if asked.export {
                    actions.push(Action::ExportHistory);
                }
                if asked.clear_history {
                    actions.push(Action::ClearHistory);
                }
                if asked.startup_apps {
                    actions.push(Action::StartupApps);
                }
                if asked.quit {
                    actions.push(Action::Quit);
                }
                asked.updates(actions);
            }
        }
    }

    /// Shows the tab with what a rule reads, and flashes it.
    fn go(&mut self, reads: Vec<verdict::Source>, now: f64) {
        self.tab = tab_of(&reads);
        self.focus = Some(Focus {
            reads,
            at: now,
            scrolled: Default::default(),
        });
    }

    /// The open rule walk, at the top of the scrolled content so a long one scrolls with the
    /// page while the headline stays put.
    fn walk(&mut self, ui: &mut Ui, view: &View) {
        if !self.walk_open || self.tab == Tab::Settings || view.walk.is_empty() {
            return;
        }
        let Some(top) = view.findings.first() else {
            return;
        };
        let go = banner_frame(finding_color(top))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                rule_walk(ui, view)
            })
            .inner;
        ui.add_space(8.0);
        if let Some(reads) = go {
            self.go(reads, ui.input(|i| i.time));
        }
    }

    fn header(&mut self, ui: &mut Ui, view: &View, actions: &mut Vec<Action>) {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("blinkengraphs")
                    .strong()
                    .size(theme::text_size(15.0)),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                // Room for the pin without running the tabs into the title.
                ui.spacing_mut().item_spacing.x = 2.0;
                if pin(ui, self.pinned).clicked() {
                    self.pinned = !self.pinned;
                }
                for (tab, label) in [
                    (Tab::Settings, "Settings"),
                    (Tab::Network, "Network"),
                    (Tab::System, "System"),
                    (Tab::Overview, "Overview"),
                ] {
                    if ui.selectable_label(self.tab == tab, label).clicked() {
                        self.select(tab);
                    }
                }
            });
        });
        ui.add_space(6.0);
        // Settings is for changing things, not reading them.
        if self.tab != Tab::Settings {
            if view.diagnostics_off {
                ui.label(RichText::new("Diagnostics off").color(theme::text_weak()));
            }
            let now = ui.input(|i| i.time);
            // Settling already holds a line that flickers (spec `rules/verdict.md`).
            let lower: Vec<(String, Color32)> = view
                .findings
                .iter()
                .skip(1)
                .map(|f| (f.headline.clone(), finding_color(f)))
                .collect();
            let (walk, sign_in) = verdict_banner(ui, view, &lower, self.walk_open);
            if walk {
                self.walk_open = !self.walk_open;
            }
            if sign_in {
                actions.push(Action::SignIn);
            }
            if self.focus.as_ref().is_some_and(|f| now - f.at >= FLASH_S) {
                self.focus = None;
            }
        }
        if let Some(e) = view.config_error {
            ui.colored_label(theme::warn(), format!("Config not loaded: {e}"));
        }
    }

    /// The graphs' range and Link, under the open rule walk and over the graphs they set, so
    /// they don't read as part of the Verdict; the walk's sparklines keep the stats window.
    fn graph_picker(&mut self, ui: &mut Ui, view: &View) {
        if self.tab == Tab::Settings {
            return;
        }
        ui.horizontal(|ui| {
            for r in Range::ALL {
                ui.selectable_value(&mut self.range, r, r.label());
            }
            // Links carry the network's graphs, not the machine's.
            if self.tab != Tab::System {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    self.link_picker(ui, view)
                });
            }
        });
        ui.add_space(6.0);
    }

    /// The Verdict's evidence: every Section's reading in one row, the path out to the
    /// internet, latency over time, the processes behind a busy machine and the connection.
    /// Each block opens its details on System or Network (ADR 0046).
    fn overview(&mut self, ui: &mut Ui, view: &View, config: &Config) {
        let mut cards = self.now_row(ui, view, config);
        if let Some(r) = path_card(ui, view, config) {
            cards.push((Section::Latency, r));
            ui.add_space(8.0);
        }
        let ping = drawn(&config.graph(Section::Latency));
        if !ping.is_empty() {
            let r = card_edged(ui, Section::Latency, verdict_edge(view), |ui| {
                self.latency_card(ui, view, config, false, &ping)
            });
            cards.push((Section::Latency, r));
        }
        if let Some(r) = events_card(ui, view) {
            cards.push((Section::Latency, r));
        }
        if let Some(r) = busy_card(ui, view) {
            ui.add_space(8.0);
            cards.push((Section::Cpu, r));
        }
        if let Some(r) = connection_card(ui, view) {
            cards.push((Section::Network, r));
        }
        if let Some(tab) = clicked_card(ui, &cards).map(details_tab) {
            self.select(tab);
        }
    }

    /// One compact tile per Section, as Task Manager's Performance list has: a name, the
    /// reading and a sparkline, in the Meter's warning colors. The full graphs are on System
    /// and Network.
    fn now_row(&self, ui: &mut Ui, view: &View, config: &Config) -> Vec<(Section, egui::Rect)> {
        let s = view.history.last_sample();
        let get = |m: Metric| s.map(|s| s.get(m)).unwrap_or(0.0);
        let mut tiles: Vec<Tile> = Vec::new();
        for section in [Section::Cpu, Section::Memory, Section::Disk] {
            let Some(&m) = metrics(&config.graph(section)).first() else {
                continue;
            };
            let v = get(m);
            let percent = m.unit() == Unit::Percent;
            tiles.push(Tile {
                section,
                value: format_value(m, v),
                color: if percent {
                    theme::level(section, (v / 100.0) as f32)
                } else {
                    theme::text()
                },
                lines: vec![self.points(view, &[self.metric_key(m)])],
                max: percent.then_some(100.0),
                cores: match (section, s) {
                    (Section::Cpu, Some(s)) => s.per_core.clone(),
                    _ => vec![],
                },
            });
        }
        let net = metrics(&config.graph(Section::Network));
        if !net.is_empty() {
            let (down, up) = (get(Metric::NetDown), get(Metric::NetUp));
            // The larger way, since both rates don't fit a fifth of the Panel.
            let value = if up > down {
                format!("↑{}/s", bytes(up))
            } else {
                format!("↓{}/s", bytes(down))
            };
            tiles.push(Tile {
                section: Section::Network,
                value,
                color: theme::text(),
                lines: net
                    .iter()
                    .map(|m| self.points(view, &[self.metric_key(*m)]))
                    .collect(),
                max: None,
                cores: vec![],
            });
        }
        if !drawn(&config.graph(Section::Latency)).is_empty()
            && let Some(p) = meters::latency_probe(config)
        {
            let reading = meters::reading(view.history, config, &p, view.now);
            let value = reading.latency_text();
            let loss = reading.loss();
            // Loss alone misses a latency fault, such as bufferbloat, that the Verdict names.
            let severity = network_severity(view.findings).max(loss_severity(loss.unwrap_or(0.0)));
            let color = match severity {
                // Nothing measured, so nothing to call good.
                Severity::Ok if loss.is_none() => theme::text_weak(),
                Severity::Ok => theme::ok(),
                s => severity_color(s),
            };
            tiles.push(Tile {
                section: Section::Latency,
                value,
                color,
                lines: vec![self.points(view, &[Key::Probe(view.history.link_of(&p).cloned(), p)])],
                max: None,
                cores: vec![],
            });
        }
        let mut cards = Vec::new();
        if tiles.is_empty() {
            return cards;
        }
        let w = self.window(view);
        ui.columns(tiles.len(), |cols| {
            for (t, ui) in tiles.into_iter().zip(cols.iter_mut()) {
                let r = card(ui, t.section, |ui| tile(ui, &t, w));
                if self.focused_section(t.section) {
                    self.flash(ui, r);
                }
                cards.push((t.section, r));
            }
        });
        ui.add_space(8.0);
        cards
    }

    /// The machine: CPU, memory and disk, and the processes behind them.
    fn system(&mut self, ui: &mut Ui, view: &View, config: &Config) {
        self.section_cards(
            ui,
            view,
            config,
            &[Section::Cpu, Section::Memory, Section::Disk],
        );
        processes(ui, view.processes, &mut self.sort);
    }

    /// Section cards two to a row, each row as tall as its taller card, so cards line up across
    /// and down. A Section with no Metric picked for the Panel is left out.
    fn section_cards(
        &self,
        ui: &mut Ui,
        view: &View,
        config: &Config,
        sections: &[Section],
    ) -> Vec<(Section, egui::Rect)> {
        let s = view.history.last_sample();
        let shown: Vec<(Section, Vec<Metric>)> = sections
            .iter()
            .map(|&section| (section, metrics(&config.graph(section))))
            .filter(|(_, m)| !m.is_empty())
            .collect();
        let mut cards = Vec::new();
        if shown.is_empty() {
            return cards;
        }
        for (row, pair) in shown.chunks(2).enumerate() {
            // Each card's own height last frame; the row is drawn at the taller of them.
            let id = ui.scope_id().with(("card-row", row));
            let last: [f32; 2] = ui.data(|d| d.get_temp(id)).unwrap_or_default();
            let mut natural = [0.0; 2];
            ui.columns(2, |cols| {
                for (i, (section, plotted)) in pair.iter().enumerate() {
                    let r = card(&mut cols[i], *section, |ui| {
                        let top = ui.cursor().top();
                        ui.set_min_height(last[0].max(last[1]));
                        self.section_card(ui, view, *section, plotted, s);
                        natural[i] = ui.cursor().top() - top;
                    });
                    if self.focused_section(*section) {
                        self.flash(&cols[i], r);
                    }
                    cards.push((*section, r));
                }
            });
            if natural != last {
                ui.data_mut(|d| d.insert_temp(id, natural));
                ui.ctx().request_repaint();
            }
            ui.add_space(8.0);
        }
        cards
    }

    fn section_card(
        &self,
        ui: &mut Ui,
        view: &View,
        section: Section,
        plotted: &[Metric],
        s: Option<&model::Sample>,
    ) {
        let primary = plotted[0];
        let duplex = plotted.contains(&Metric::NetDown) && plotted.contains(&Metric::NetUp);
        let title = RichText::new(card_title(view, section))
            .color(accent(section))
            .strong();
        let navigable = self.tab == Tab::Overview;
        if duplex {
            // Two rates and a Link's name don't fit one row of a half-width card: the rates
            // go under the title rather than over it.
            let down = s.map(|s| s.get(Metric::NetDown)).unwrap_or(0.0);
            let up = s.map(|s| s.get(Metric::NetUp)).unwrap_or(0.0);
            let text = format!("↓{}/s ↑{}/s", bytes(down), bytes(up));
            card_header(ui, title, None, navigable);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new(text).size(theme::text_size(16.0)).strong());
                });
            });
        } else {
            let v = s.map(|s| s.get(primary)).unwrap_or(0.0);
            let value = RichText::new(format_value(primary, v))
                .size(theme::text_size(18.0))
                .strong();
            card_header(ui, title, Some(value), navigable);
        }
        let series: Vec<_> = plotted
            .iter()
            .enumerate()
            .map(|(i, m)| {
                let st = theme::style();
                let (color, stroke) = match (i, m) {
                    (_, Metric::NetUp) => (theme::upload(), st.upload_stroke),
                    (0, _) => (accent(section), st.stroke(section)),
                    _ => (theme::series(i), palette::Stroke::Solid),
                };
                (
                    m.label(),
                    color,
                    stroke,
                    self.points(view, &[self.metric_key(*m)]),
                )
            })
            .collect();
        let fmt = move |v: f64| match primary.unit() {
            Unit::BytesPerSec => format!("{}/s", bytes(v)),
            Unit::Percent => format!("{v:.0}%"),
            _ => format!("{v:.0}"),
        };
        sparkplot(
            ui,
            &format!("{section:?}"),
            series,
            matches!(primary.unit(), Unit::Percent).then_some(100.0),
            70.0,
            fmt,
            self.window(view),
            match (section, s) {
                (Section::Cpu, Some(s)) => &s.per_core,
                _ => &[],
            },
        );
        ui.horizontal_wrapped(|ui| {
            // An item moves whole to the next line rather than breaking inside.
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            for m in Metric::ALL
                .iter()
                .filter(|m| m.section() == section && !plotted.contains(m))
            {
                let v = s.map(|s| s.get(*m)).unwrap_or(0.0);
                ui.label(
                    RichText::new(format!("{} {}", m.label(), format_value(*m, v)))
                        .small()
                        .weak(),
                );
            }
        });
    }

    fn latency_card(&self, ui: &mut Ui, view: &View, config: &Config, all: bool, shown: &[Series]) {
        let (latency, loss) = (
            shown.contains(&Series::Latency),
            shown.contains(&Series::Loss),
        );
        let probes = latency_probes(view.history, config, all);
        let lines = self.drawn_latency_lines(view, config, all);
        let value = probes.first().map(|p| {
            let reading = meters::reading(view.history, config, p, view.now);
            let rtt = reading.latency_text();
            let text = match reading.loss().filter(|_| loss) {
                Some(l) if latency => format!("{rtt}  {:.0}% loss", l * 100.0),
                Some(l) => format!("{:.0}% loss", l * 100.0),
                None => rtt,
            };
            RichText::new(text).size(theme::text_size(18.0)).strong()
        });
        card_header(
            ui,
            RichText::new("Latency")
                .color(accent(Section::Latency))
                .strong(),
            value,
            !all,
        );
        let series: Vec<(String, Color32, Vec<Point>)> = lines
            .iter()
            .map(|l| {
                (
                    line_name(config, &l.probe, l.named.as_ref(), view.links),
                    theme::probe(&l.probe, config.line_slot(&l.probe)),
                    l.points.clone(),
                )
            })
            .collect();
        let markers = self.link_markers(view);
        multiplot(
            ui,
            "latency",
            &series,
            &markers,
            if all { 180.0 } else { 110.0 },
            self.window(view),
        );
        ui.horizontal_wrapped(|ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            for line in &lines {
                let (l, p) = (&line.link, &line.probe);
                let name = line_name(config, p, line.named.as_ref(), view.links);
                let v = config.probe_view(p);
                let reading = meters::reading_on(view.history, config, l.as_ref(), p, view.now);
                let st = view.history.now_on(l.as_ref(), p, view.now);
                if let Some(why) = reading.unsent(p) {
                    // The dot is in the text, so a line never breaks between them.
                    let text = format!("●  {name}  {why}");
                    let mut r = ui.label(RichText::new(text).small().color(theme::text_weak()));
                    if reading == Reading::NotSent {
                        r = r.on_hover_text("The OS refused to send it, as a VPN does to other adapters. Not counted as loss.");
                    }
                    if self.focused_probe(p) {
                        self.flash(ui, r.rect);
                    }
                    continue;
                }
                // A p50 readout is the plain RTT, so it goes unnamed (spec `rules/probe-stats.md`).
                let named = match v.aggregate {
                    model::Aggregate::P50 => String::new(),
                    a => format!("{} ", a.label()),
                };
                let text = format!(
                    "●  {name}  {}{}",
                    latency_and_loss(&reading, &named),
                    st.as_ref()
                        .and_then(|s| s.jitter_ms)
                        .map(|j| format!("  ±{j:.0}"))
                        .unwrap_or_default(),
                );
                let r = ui.label(
                    RichText::new(text)
                        .small()
                        .color(theme::probe(p, config.line_slot(p))),
                );
                if self.focused_probe(p) {
                    self.flash(ui, r.rect);
                }
            }
        });
        let dns: Vec<Probe> = probes
            .iter()
            .filter(|p| all && matches!(p.scheme, Scheme::Dns { .. }))
            .cloned()
            .collect();
        if !dns.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                for p in &dns {
                    let v = config.probe_view(p);
                    let reading = meters::reading(view.history, config, p, view.now);
                    let named = format!("{} ", v.aggregate.label());
                    let text = format!(
                        "{}  {}",
                        config.probe_name(p),
                        reading
                            .unsent(p)
                            .unwrap_or_else(|| latency_and_loss(&reading, &named)),
                    );
                    let r = ui.label(RichText::new(text).small().color(theme::text_weak()));
                    if self.focused_probe(p) {
                        self.flash(ui, r.rect);
                    }
                }
            });
        }
    }

    /// Throughput is the picked Link's adapter when one is picked, else the Followed Adapter's;
    /// every other Metric belongs to the machine.
    fn metric_key(&self, m: Metric) -> Key {
        match (&self.link, m) {
            (Some(l), Metric::NetDown | Metric::NetUp) => Key::LinkMetric(l.clone(), m),
            _ => Key::Metric(m),
        }
    }

    /// The (Link, Probe)s with results in the shown range, of the picked Link when one is.
    fn latency_keys(
        &self,
        view: &View,
        config: &Config,
        all: bool,
    ) -> Vec<(Option<LinkId>, Probe)> {
        let mut v: Vec<(Option<LinkId>, Probe)> = view
            .history
            .probe_keys(self.range.history(), view.now)
            .into_iter()
            .filter(|(l, _)| self.link.is_none() || *l == self.link)
            .filter(|(_, p)| is_line(config, p, all))
            .collect();
        v.sort_by_key(|(l, p)| (p.host(), p.to_string(), l.clone()));
        v
    }

    /// When the followed Link changed, and to which, on ranges drawn from Raw (spec
    /// `rules/history.md`). The first entry is the Link History started on, not a change.
    fn link_markers(&self, view: &View) -> Vec<(f64, String)> {
        if self.range.history().source() != history::range::Source::Raw {
            return vec![];
        }
        view.history
            .link_changes()
            .into_iter()
            .map(|(at, l)| {
                let name = l.map_or("no network".into(), |l| link_alias(&l, view.links));
                (at as f64 - view.now as f64, name)
            })
            .collect()
    }

    /// Lets the user graph one Link, once more than one has results in the shown range.
    fn link_picker(&mut self, ui: &mut Ui, view: &View) {
        let mut links: Vec<Option<LinkId>> = view
            .history
            .probe_keys(self.range.history(), view.now)
            .into_iter()
            .map(|(l, _)| l)
            .chain(self.link.clone().map(Some))
            .collect();
        links.sort();
        links.dedup();
        if links.len() < 2 && self.link.is_none() {
            return;
        }
        let name = |l: &Option<LinkId>| match l {
            None => "Unknown Link".to_string(),
            Some(id) => link_alias(id, view.links),
        };
        let selected = self
            .link
            .clone()
            .map_or("Every Link".to_string(), |l| name(&Some(l)));
        egui::ComboBox::from_id_salt("link")
            .selected_text(selected)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.link, None, "Every Link");
                for l in links.into_iter().flatten() {
                    let text = name(&Some(l.clone()));
                    ui.selectable_value(&mut self.link, Some(l), text);
                }
            });
    }

    /// The network: every Probe's latency, throughput, Hop Traces and the Public Address.
    fn network(&self, ui: &mut Ui, view: &View, config: &Config, actions: &mut Vec<Action>) {
        let all = [Series::Latency, Series::Loss];
        card_edged(ui, Section::Latency, verdict_edge(view), |ui| {
            self.latency_card(ui, view, config, true, &all)
        });
        ui.add_space(8.0);
        let throughput = metrics(&config.graph(Section::Network));
        if !throughput.is_empty() {
            let s = view.history.last_sample();
            let r = card(ui, Section::Network, |ui| {
                self.section_card(ui, view, Section::Network, &throughput, s)
            });
            if self.focused_section(Section::Network) {
                self.flash(ui, r);
            }
        }
        for (trace, name) in config.traces() {
            ui.add_space(8.0);
            card(ui, Section::Latency, |ui| {
                let unsent = meters::reading(view.history, config, &trace, view.now).unsent(&trace);
                hop_table(ui, view.history, &trace, &name, unsent)
            });
        }
        if let Some(public) = view.public {
            ui.add_space(8.0);
            card(ui, Section::Network, |ui| {
                if public_card(ui, public) {
                    actions.push(Action::RefreshPublic);
                }
            });
        }
    }

    fn window(&self, view: &View) -> Window {
        Window {
            now: view.now as f64,
            secs: self.range.secs(view.history, view.now) as f64,
            aggregate: self.graph_aggregate,
        }
    }

    /// The latency lines with a result in range. With no Link picked, a Probe is one line
    /// across every Link it ran on, since it runs on the followed Link alone (ADR 0034), with
    /// its legend read on the followed Link. A line with no result in range would only fill the
    /// legend with dashes.
    fn drawn_latency_lines(&self, view: &View, config: &Config, all: bool) -> Vec<LatencyLine> {
        let keys = self.latency_keys(view, config, all);
        let lines: Vec<LatencyLine> = match &self.link {
            Some(_) => keys
                .into_iter()
                .map(|(l, p)| LatencyLine {
                    points: self.points(view, &[Key::Probe(l.clone(), p.clone())]),
                    named: l.clone(),
                    link: l,
                    probe: p,
                })
                .collect(),
            None => {
                let mut probes: Vec<Probe> = keys.iter().map(|(_, p)| p.clone()).collect();
                probes.dedup();
                probes
                    .into_iter()
                    .map(|p| {
                        let of: Vec<Key> = keys
                            .iter()
                            .filter(|(_, q)| *q == p)
                            .map(|(l, q)| Key::Probe(l.clone(), q.clone()))
                            .collect();
                        LatencyLine {
                            points: self.points(view, &of),
                            named: None,
                            link: view.history.link_of(&p).cloned(),
                            probe: p,
                        }
                    })
                    .collect()
            }
        };
        lines
            .into_iter()
            .filter(|l| {
                l.points
                    .iter()
                    .any(|g| matches!(g.state, State::Value | State::Lost))
                    || meters::reading_on(view.history, config, l.link.as_ref(), &l.probe, view.now)
                        == Reading::NotSent
            })
            .collect()
    }

    /// Whether the rule clicked last reads `p`.
    fn focused_probe(&self, p: &Probe) -> bool {
        self.focus.as_ref().is_some_and(|f| {
            f.reads
                .iter()
                .any(|r| matches!(r, verdict::Source::Probe(q) if q == p))
        })
    }

    /// Whether the rule clicked last reads a Metric of `section`.
    fn focused_section(&self, section: Section) -> bool {
        self.focus.as_ref().is_some_and(|f| {
            f.reads
                .iter()
                .any(|r| matches!(r, verdict::Source::Metric(m) if m.section() == section))
        })
    }

    /// Lights `rect`, fading over `FLASH_S`, and scrolls the first one lit into view.
    fn flash(&self, ui: &Ui, rect: egui::Rect) {
        let Some(f) = &self.focus else { return };
        let age = ui.input(|i| i.time) - f.at;
        if !(0.0..FLASH_S).contains(&age) {
            return;
        }
        if !f.scrolled.replace(true) {
            ui.scroll_to_rect(rect, Some(Align::Center));
        }
        let a = (1.0 - age / FLASH_S) as f32;
        let c = ui.visuals().selection.bg_fill;
        let r = rect.expand(3.0);
        let p = ui.painter();
        p.rect_filled(r, theme::radius(), c.gamma_multiply(0.18 * a));
        p.rect_stroke(
            r,
            theme::radius(),
            egui::Stroke::new(2.0, c.gamma_multiply(a)),
            egui::StrokeKind::Outside,
        );
        ui.ctx().request_repaint();
    }

    fn points(&self, view: &View, keys: &[Key]) -> Vec<Point> {
        view.history
            .series_of(keys, self.range.history(), view.now, self.graph_aggregate)
    }
}

/// One Section's tile on the Overview's row.
struct Tile {
    section: Section,
    value: String,
    color: Color32,
    lines: Vec<Vec<Point>>,
    /// The graph's top, for percentages; otherwise the data's.
    max: Option<f64>,
    /// Each logical CPU's busy %, drawn as bars beside the CPU line.
    cores: Vec<f32>,
}

fn tile(ui: &mut Ui, t: &Tile, w: Window) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(short_label(t.section))
                .small()
                .color(accent(t.section))
                .strong(),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(RichText::new("›").small().weak());
        });
    });
    // The largest size the whole reading fits at, so a rate such as "↑10.7 MB/s" never
    // loses its unit to an ellipsis in a fifth of the Panel.
    let width = ui.available_width();
    let measure = |size: f32| {
        let font = egui::FontId::proportional(theme::text_size(size));
        ui.painter()
            .layout_no_wrap(t.value.clone(), font, t.color)
            .size()
    };
    let size = [14.0, 12.0, 11.0, 10.0]
        .into_iter()
        .find(|s| measure(*s).x <= width)
        .unwrap_or(10.0);
    let shrunk = (measure(14.0).y - measure(size).y).max(0.0);
    ui.add(
        egui::Label::new(
            RichText::new(&t.value)
                .size(theme::text_size(size))
                .strong()
                .color(t.color),
        )
        .truncate(),
    );
    // Keep the sparkline level with its neighbors' when the reading shrank.
    ui.add_space(shrunk);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), egui::Sense::hover());
    // Each core now, muted, behind the history line in the text color with a card-colored halo,
    // so the line reads over any bar and neither relies on hue alone.
    let overlay = !t.cores.is_empty();
    if overlay {
        core_bars_muted(ui, rect, &t.cores);
    }
    let top = t.max.unwrap_or_else(|| {
        t.lines
            .iter()
            .flatten()
            .filter_map(|p| p.value)
            .fold(0.0, f64::max)
    });
    let colors = [accent(t.section), theme::upload()];
    for (line, color) in t.lines.iter().zip(colors) {
        if overlay {
            spark_stroke(ui, rect, line, top, w, (4.0, theme::card_fill()));
            spark_stroke(ui, rect, line, top, w, (1.5, theme::text()));
        } else {
            spark(ui, rect, line, top, w, color);
        }
    }
}

/// One bar per logical CPU, faded to sit behind a line: each at a third of its load color with
/// a full-color 1 px cap so its height still reads.
fn core_bars_muted(ui: &Ui, rect: egui::Rect, per_core: &[f32]) {
    ui.painter_at(rect)
        .extend(muted_core_shapes(rect, per_core));
}

fn muted_core_shapes(rect: egui::Rect, per_core: &[f32]) -> Vec<egui::Shape> {
    let w = rect.width() / per_core.len().max(1) as f32;
    let gap = if w >= 4.0 {
        (w * 0.15).clamp(1.0, 3.0)
    } else {
        0.0
    };
    let mut out = Vec::new();
    for (i, v) in per_core.iter().enumerate() {
        let share = (v / 100.0).clamp(0.0, 1.0);
        let x = rect.left() + i as f32 * w;
        let top = rect.bottom() - (rect.height() * share).max(1.0);
        let bar = egui::Rect::from_x_y_ranges(x..=x + w - gap, top..=rect.bottom());
        let c = theme::level(Section::Cpu, share);
        out.push(egui::Shape::rect_filled(bar, 0.0, c.gamma_multiply(0.35)));
        let cap = egui::Rect::from_x_y_ranges(bar.x_range(), top..=top + 1.0);
        out.push(egui::Shape::rect_filled(cap, 0.0, c));
    }
    out
}

/// A Section's name as its tile shows it: the Meter's names, which fit a fifth of the Panel.
fn short_label(s: Section) -> &'static str {
    match s {
        Section::Network => "NET",
        Section::Latency => "PING",
        s => s.label(),
    }
}

/// A line with no axes, the newest value at the right edge; a gap where nothing was recorded.
fn spark(ui: &Ui, rect: egui::Rect, points: &[Point], top: f64, w: Window, color: Color32) {
    spark_stroke(ui, rect, points, top, w, (1.5, color));
}

fn spark_stroke(
    ui: &Ui,
    rect: egui::Rect,
    points: &[Point],
    top: f64,
    w: Window,
    stroke: (f32, Color32),
) {
    if top <= 0.0 || w.secs <= 0.0 {
        return;
    }
    let at = |pt: &Point, v: f64| {
        let x = rect.left() + ((pt.at as f64 - (w.now - w.secs)) / w.secs) as f32 * rect.width();
        let y = rect.bottom() - (v / top).clamp(0.0, 1.0) as f32 * rect.height();
        egui::pos2(x, y)
    };
    let mut run: Vec<egui::Pos2> = Vec::new();
    for pt in points {
        match pt.value {
            Some(v) => run.push(at(pt, v)),
            None => {
                theme::line(ui, rect, std::mem::take(&mut run), stroke.0, stroke.1);
            }
        }
    }
    theme::line(ui, rect, run, stroke.0, stroke.1);
}

/// "p95 12 ms  0%", with `named` before a latency only; just "–" when nothing was measured.
fn latency_and_loss(reading: &Reading, named: &str) -> String {
    let latency = reading.latency_text();
    match reading {
        Reading::Measured {
            value: Some(_),
            loss,
        } => format!("{named}{latency}  {:.0}%", loss * 100.0),
        Reading::Measured { loss, .. } => format!("{latency}  {:.0}%", loss * 100.0),
        _ => latency,
    }
}

fn loss_severity(loss: f32) -> Severity {
    path::severity(loss)
}

/// One stop on the path.
struct Stop {
    name: String,
    detail: String,
    color: Color32,
}

/// The path out, as PingPlotter's trace graph reads it, in one line: this PC, the Gateway,
/// the first hop past the home network, and the target, each with its latency and loss, so
/// where loss starts shows where the fault is (spec rules/path.md). `None` without a Path.
fn path_card(ui: &mut Ui, view: &View, config: &Config) -> Option<egui::Rect> {
    let path = view.path?;
    let link = followed_link(view);
    let rtt = |v: Option<f32>| v.map(|r| model::rtt_text(r as f64)).unwrap_or("—".into());
    let stop = |s: &path::Stop| Stop {
        name: match s.kind {
            path::Kind::Device => "This PC".into(),
            path::Kind::Gateway => "Gateway".into(),
            path::Kind::Isp => "ISP".into(),
            path::Kind::Target => config.probe_name(&path.target),
        },
        detail: match s.stat {
            Some(path::Stat {
                loss: Some(loss),
                rtt_ms,
            }) => format!("{}  {:.0}%", rtt(rtt_ms), loss * 100.0),
            // The Gateway, when its silence is no loss.
            Some(_) => "ignores ping".into(),
            None => link.map(|l| l.alias.clone()).unwrap_or_default(),
        },
        color: severity_color(s.severity),
    };
    let stops: Vec<Stop> = path.stops.iter().map(stop).collect();
    Some(card(ui, Section::Latency, |ui| {
        card_header(
            ui,
            RichText::new("Path")
                .color(accent(Section::Latency))
                .strong(),
            None,
            true,
        );
        let (rect, _) =
            ui.allocate_exact_size(vec2(ui.available_width(), 12.0), egui::Sense::hover());
        let n = stops.len();
        let x = |i: usize| rect.left() + rect.width() * (i as f32 + 0.5) / n as f32;
        let p = ui.painter();
        // Each segment in the color of the stop it reaches, so a fault colors the way in.
        for (i, s) in stops.iter().enumerate().skip(1) {
            p.line_segment(
                [
                    egui::pos2(x(i - 1), rect.center().y),
                    egui::pos2(x(i), rect.center().y),
                ],
                (2.0, s.color.gamma_multiply(0.6)),
            );
        }
        for (i, s) in stops.iter().enumerate() {
            theme::dot(p, egui::pos2(x(i), rect.center().y), 5.0, s.color);
        }
        ui.columns(n, |cols| {
            for (s, ui) in stops.iter().zip(cols.iter_mut()) {
                ui.vertical_centered(|ui| {
                    ui.add(egui::Label::new(RichText::new(&s.name).small().strong()).truncate());
                    ui.add(egui::Label::new(RichText::new(&s.detail).small().weak()).truncate());
                });
            }
        });
    }))
}

fn followed_link<'a>(view: &View<'a>) -> Option<&'a Link> {
    let f = view.history.followed()?;
    view.links.iter().find(|l| &l.id == f)
}

/// The Episodes shown on the Overview.
const EVENTS_SHOWN: usize = 4;

/// What went wrong recently, newest first: each Episode's worst headline, when it ended and
/// how long it lasted, so a fault that cleared before the Panel opened still shows.
fn events_card(ui: &mut Ui, view: &View) -> Option<egui::Rect> {
    if view.episodes.is_empty() {
        return None;
    }
    ui.add_space(8.0);
    Some(card(ui, Section::Latency, |ui| {
        card_header(ui, RichText::new("Recent events").strong(), None, true);
        for e in view.episodes.iter().take(EVENTS_SHOWN) {
            ui.horizontal(|ui| {
                dot(ui, severity_color(e.severity), 4.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new(episode_when(e, view.now)).small().weak());
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add(egui::Label::new(RichText::new(&e.headline).small()).truncate())
                            .on_hover_text(&e.headline);
                    });
                });
            });
        }
    }))
}

/// "now · 3 min" while it shows, else "12 min ago · 40 s".
fn episode_when(e: &verdict::Episode, now: u64) -> String {
    // Its last run counts as a whole second.
    let lasted = e.end.saturating_sub(e.start) + 1;
    let lasted = match lasted {
        s if s < 120 => format!("{s} s"),
        s if s < 7200 => format!("{} min", s / 60),
        s => format!("{} h", s / 3600),
    };
    if e.open {
        format!("now · {lasted}")
    } else {
        format!("{} · {lasted}", ago(now.saturating_sub(e.end) as f64))
    }
}

/// The three processes with the most Impact, only while CPU, memory or disk is past the
/// Meter's warning level: the "who" behind a slow machine, as iStat Menus lists top apps.
fn busy_card(ui: &mut Ui, view: &View) -> Option<egui::Rect> {
    let s = view.history.last_sample()?;
    let busy = [Metric::CpuBusy, Metric::MemCommit, Metric::DiskBusy]
        .into_iter()
        .any(|m| s.get(m) / 100.0 >= palette::METER_WARN as f64);
    if !busy || view.processes.is_empty() {
        return None;
    }
    let impact = impact_scorer(view.processes);
    let mut rows: Vec<&ProcessRow> = view.processes.iter().collect();
    rows.sort_by(|a, b| impact(b).total_cmp(&impact(a)));
    let r = card(ui, Section::Cpu, |ui| {
        card_header(ui, RichText::new("Busiest processes").strong(), None, true);
        for r in rows.into_iter().take(3) {
            ui.horizontal(|ui| {
                impact_bar(ui, impact(r));
                ui.add(egui::Label::new(RichText::new(&r.name)).truncate());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!(
                            "{:.0}%  {}",
                            r.cpu_pct,
                            size(r.memory_bytes as f64)
                        ))
                        .small()
                        .weak(),
                    );
                });
            });
        }
    });
    Some(r)
}

/// What a call with IT or the ISP asks first: the adapter, its addresses and the Public
/// Address. Network's cards copy them.
fn connection_card(ui: &mut Ui, view: &View) -> Option<egui::Rect> {
    let link = followed_link(view);
    if link.is_none() && view.public.is_none() {
        return None;
    }
    ui.add_space(8.0);
    Some(card(ui, Section::Network, |ui| {
        let title = match link {
            Some(l) => format!("Connection · {}", l.alias),
            None => "Connection".into(),
        };
        card_header(
            ui,
            RichText::new(title)
                .color(accent(Section::Network))
                .strong(),
            None,
            true,
        );
        ui.horizontal_wrapped(|ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            let mut item = |label: &str, value: String| {
                ui.label(RichText::new(label).small().weak());
                ui.label(RichText::new(value).small());
                ui.add_space(6.0);
            };
            if let Some(l) = link {
                if let Some(a) = l.source_v4 {
                    item("Local", a.to_string());
                }
                if let Some(a) = l.source_v6 {
                    item("Local", a.to_string());
                }
            }
            if let Some(public) = view.public {
                for (v6, r) in [false, true].into_iter().zip(public) {
                    if public_address(r).is_some() {
                        item("Public", public_line(v6, r).0);
                    }
                }
            }
        });
    }))
}

/// The Public Address per IP version, shown as the spec says; it never feeds the Verdict.
/// The Public Address card; true when its refresh button was clicked. Clicking an address
/// copies it.
fn public_card(ui: &mut Ui, readings: &[probe::public::Reading; 2]) -> bool {
    let mut refresh = false;
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("Public Address")
                .color(accent(Section::Network))
                .strong(),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            refresh = ui
                .small_button("⟳")
                .on_hover_text("Look up the Public Address again")
                .clicked();
        });
    });
    for (v6, r) in [false, true].into_iter().zip(readings) {
        let (text, flagged) = public_line(v6, r);
        ui.horizontal(|ui| {
            ui.label(RichText::new(if v6 { "IPv6" } else { "IPv4" }).weak());
            let t = RichText::new(text);
            let t = if flagged { t.color(theme::warn()) } else { t };
            match public_address(r) {
                Some(addr) => {
                    let label = ui.add(egui::Label::new(t).sense(egui::Sense::click()));
                    let label = if public_asn(r).is_some() {
                        label.on_hover_text(
                            "Click to copy the address. AS is the Autonomous System: the \
                             network, usually your ISP, that this address is routed through.",
                        )
                    } else {
                        label.on_hover_text("Click to copy the address")
                    };
                    if label.clicked() {
                        ui.ctx().copy_text(addr.to_string());
                    }
                }
                None => {
                    ui.label(t);
                }
            }
        });
    }
    refresh
}

/// The one address a reading names, to copy.
fn public_address(r: &probe::public::Reading) -> Option<std::net::IpAddr> {
    use probe::public::Reading;
    match r {
        Reading::Agree { address, .. } | Reading::Single { address, .. } => Some(*address),
        Reading::Nat64(a) => Some(*a),
        Reading::Differ { .. } | Reading::None => None,
    }
}

fn public_asn(r: &probe::public::Reading) -> Option<&str> {
    use probe::public::Reading;
    match r {
        Reading::Agree { asn, .. } | Reading::Single { asn, .. } | Reading::Differ { asn, .. } => {
            asn.as_deref()
        }
        Reading::Nat64(_) | Reading::None => None,
    }
}

pub use probe::public::line as public_line;

/// "icmp 1.1.1.1 · Wi-Fi": the Probe, and its Link's adapter when known.
/// The tab that holds a Section's details.
fn details_tab(s: Section) -> Tab {
    match s {
        Section::Network | Section::Latency => Tab::Network,
        _ => Tab::System,
    }
}

/// The card under a click, read from the pointer rather than as a widget, so the graphs
/// beneath keep their hover readouts. A hovered card lightens and takes its Section's color
/// at the edge, as a clickable Fluent card does, and shows the hand cursor.
fn clicked_card(ui: &Ui, cards: &[(Section, egui::Rect)]) -> Option<Section> {
    let (pos, clicked) = ui.input(|i| (i.pointer.hover_pos(), i.pointer.primary_clicked()));
    let (s, r) = cards
        .iter()
        .find(|(_, r)| pos.is_some_and(|p| r.contains(p)))?;
    // Painted over the drawn card, so a translucent wash rather than a new fill.
    let wash = if ui.visuals().dark_mode {
        Color32::from_white_alpha(10)
    } else {
        Color32::from_black_alpha(8)
    };
    let p = ui.painter();
    p.rect_filled(*r, theme::radius(), wash);
    p.rect_stroke(
        *r,
        theme::radius(),
        egui::Stroke::new(1.0, accent(*s).gamma_multiply(0.7)),
        egui::StrokeKind::Inside,
    );
    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    clicked.then_some(*s)
}

/// A card's title on the left and its value on the right; the title gives way, truncated,
/// before it would run under the value. A card that opens details ends in a chevron, as a
/// clickable WinUI SettingsCard does.
fn card_header(ui: &mut Ui, title: RichText, value: Option<RichText>, navigable: bool) {
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if navigable {
                ui.label(RichText::new("›").size(theme::text_size(18.0)).weak());
            }
            if let Some(v) = value {
                ui.label(v);
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add(egui::Label::new(title).truncate());
            });
        });
    });
}

/// One latency line: its points, the Link its legend reads, and the Link in its name, if any.
struct LatencyLine {
    probe: Probe,
    link: Option<LinkId>,
    named: Option<LinkId>,
    points: Vec<Point>,
}

/// A line's name: its scheme, then its row's label, as `https Cloudflare IPv4`, since several
/// Probes of one host share a label.
fn line_name(config: &Config, p: &Probe, link: Option<&LinkId>, links: &[Link]) -> String {
    let name = format!("{} {}", p.scheme.word(), config.probe_name(p));
    match link {
        Some(l) => format!("{name} · {}", link_alias(l, links)),
        None => name,
    }
}

/// The adapter's name, or the Link's id once it is gone.
/// The adapter's name. A Link no longer up, such as the same adapter under the identity it had
/// before, is named after its adapter and marked earlier, rather than shown as a raw id.
fn link_alias(id: &LinkId, links: &[Link]) -> String {
    if let Some(l) = links.iter().find(|l| l.id == *id) {
        return l.alias.clone();
    }
    match links.iter().find(|l| l.id.luid == id.luid) {
        Some(l) => format!("{} (earlier)", l.alias),
        None => "earlier network".to_string(),
    }
}

/// Whether `p` draws a latency line: its row graphs latency or loss, and off the Network tab
/// only ICMP does. DNS and HTTP answers read as figures; `public` and local Probes have no RTT.
fn is_line(config: &Config, p: &Probe, all: bool) -> bool {
    let kind = match p.scheme {
        Scheme::Icmp => true,
        Scheme::Tcp(_) | Scheme::Http { .. } | Scheme::Trace { .. } => all,
        _ => false,
    };
    kind && (config.graphs(p, Series::Latency) || config.graphs(p, Series::Loss))
}

fn latency_probes(h: &History, config: &Config, all: bool) -> Vec<Probe> {
    let mut v: Vec<Probe> = h
        .probes()
        .into_iter()
        .filter(|p| is_line(config, p, all) || (all && matches!(p.scheme, Scheme::Dns { .. })))
        .collect();
    v.sort_by_key(|p| (p.host(), p.to_string()));
    v
}

/// The series of a Section's graph, once each.
fn drawn(shown: &[(Probe, Series)]) -> Vec<Series> {
    let mut v: Vec<Series> = Vec::new();
    for (_, s) in shown {
        if !v.contains(s) {
            v.push(*s);
        }
    }
    v
}

/// The Metrics a Section card plots: those its graph names that share the first one's unit, so
/// one axis fits them all. The rest read as figures under the plot.
fn metrics(shown: &[(Probe, Series)]) -> Vec<Metric> {
    let all: Vec<Metric> = drawn(shown)
        .into_iter()
        .filter_map(Series::metric)
        .collect();
    let Some(unit) = all.first().map(|m| m.unit()) else {
        return all;
    };
    all.into_iter().filter(|m| m.unit() == unit).collect()
}

/// A push-pin: upright and filled when pinned, tilted and hollow when not.
fn pin(ui: &mut Ui, pinned: bool) -> egui::Response {
    let size = theme::text_size(12.0);
    let (rect, r) = ui.allocate_exact_size(vec2(size, size), egui::Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, pinned, "Pin open"));
    let r = r.on_hover_text(if pinned {
        "Pinned: stays open. Click to unpin"
    } else {
        "Pin open, so clicking elsewhere doesn't close it"
    });
    let color = if pinned {
        // The selected tab's color: pinned reads as switched on.
        ui.visuals().selection.bg_fill
    } else if r.hovered() {
        ui.visuals().strong_text_color()
    } else {
        theme::text_weak()
    };
    let c = rect.center();
    let s = size / 18.0;
    let tilt = if pinned {
        0.0
    } else {
        -std::f32::consts::FRAC_PI_4
    };
    let at =
        |x: f32, y: f32| c + egui::emath::Rot2::from_angle(tilt) * egui::Vec2::new(x * s, y * s);
    let p = ui.painter();
    let stroke = egui::Stroke::new((1.5 * s).max(1.0), color);
    // Head, collar, then the needle.
    let head = [at(-3.0, -7.0), at(3.0, -7.0), at(2.0, -1.0), at(-2.0, -1.0)];
    if pinned {
        p.add(egui::Shape::convex_polygon(head.to_vec(), color, stroke));
    } else {
        p.add(egui::Shape::closed_line(head.to_vec(), stroke));
    }
    p.line_segment([at(-5.0, -1.0), at(5.0, -1.0)], stroke);
    p.line_segment([at(0.0, -1.0), at(0.0, 7.0)], stroke);
    r
}

/// The top Finding and the lower ones. Says whether the head was clicked, to fold or unfold
/// the rule walk (`open` turns the chevron), and whether Sign in was.
fn verdict_banner(
    ui: &mut Ui,
    view: &View,
    lower: &[(String, Color32)],
    open: bool,
) -> (bool, bool) {
    let (findings, walk) = (view.findings, view.walk);
    let Some(top) = findings.first() else {
        return (false, false);
    };
    let color = finding_color(top);
    let mut clicked = false;
    let mut signed_in = false;
    banner_frame(color).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let head = ui.vertical(|ui| {
            ui.horizontal_top(|ui| {
                dot(ui, color, 5.0);
                let headline = egui::Label::new(
                    RichText::new(&top.headline)
                        .size(theme::text_size(15.0))
                        .strong(),
                )
                .wrap();
                if walk.is_empty() {
                    ui.add(headline);
                } else {
                    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                        ui.label(RichText::new(if open { "⌃" } else { "⌄" }).weak());
                        // Left-aligned in the space the chevron leaves; added straight into
                        // the right-to-left layout, a short headline hugs the chevron.
                        ui.with_layout(Layout::left_to_right(Align::Min), |ui| {
                            ui.add(headline.selectable(false));
                        });
                    });
                }
            });
            for (headline, color) in lower {
                ui.add(
                    egui::Label::new(
                        RichText::new(format!("   {headline}"))
                            .small()
                            .color(*color),
                    )
                    .selectable(false),
                );
            }
        });
        // Below the head, outside the area a click folds the walk in.
        signed_in = sign_in(ui, findings);
        if walk.is_empty() {
            return;
        }
        let r = ui
            .interact(
                head.response.rect,
                ui.scope_id().with("verdict-head"),
                egui::Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        r.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::Role::Button,
                true,
                open,
                "How the Verdict was reached",
            )
        });
        if r.clicked() {
            clicked = true;
        }
    });
    (clicked, signed_in)
}

/// The Sign in link a Captive Portal Finding carries (spec `rules/verdict.md`, Captive
/// Portal); true when clicked.
fn sign_in(ui: &mut Ui, findings: &[Finding]) -> bool {
    if !findings
        .iter()
        .any(|f| f.domain == verdict::FaultDomain::CaptivePortal)
    {
        return false;
    }
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.add_space(14.0);
        // A button: the theme draws links in the text color, which reads as a label.
        ui.button(RichText::new("Sign in").strong())
            .on_hover_text("Open the network's sign-in page in your browser")
            .clicked()
    })
    .inner
}

/// Its severity's color, or weak text where nothing is judged yet (spec `rules/verdict-state.md`).
fn finding_color(f: &verdict::Finding) -> Color32 {
    f.judged().map_or(theme::text_weak(), severity_color)
}

/// The Verdict's box, in its severity's color; the open rule walk below it takes the same.
fn banner_frame(color: Color32) -> egui::Frame {
    egui::Frame::new()
        .fill(color.gamma_multiply(0.15))
        .stroke(egui::Stroke::new(1.0, color.gamma_multiply(0.6)))
        .corner_radius(theme::radius())
        .inner_margin(10.0)
}

/// Each rule in the order the Verdict checks it, with the numbers it compared and a sparkline
/// of what it read over the stats window. A click on a rule asks for the tab with its data.
fn rule_walk(ui: &mut Ui, view: &View) -> Option<Vec<verdict::Source>> {
    use verdict::Outcome;
    ui.label(
        RichText::new(format!(
            "The rules in the order the Verdict checks them, over the last {} s (latency: {} s):",
            view.history.window_s(),
            view.history.latency_window_s()
        ))
        .small()
        .weak(),
    );
    let mut go = None;
    for (i, s) in view.walk.iter().enumerate() {
        ui.separator();
        let (mark, color) = match s.outcome {
            Outcome::Passed => ("✓", severity_color(Severity::Ok)),
            Outcome::Skipped => ("–", theme::text_weak()),
            Outcome::Fired => ("!", severity_color(Severity::Warn)),
        };
        let row = ui.horizontal_top(|ui| {
            ui.add_sized(
                vec2(theme::text_size(14.0), 0.0),
                egui::Label::new(RichText::new(mark).strong().color(color)),
            );
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                let check = RichText::new(s.check);
                ui.add(
                    egui::Label::new(match s.outcome {
                        Outcome::Fired => check.strong().color(color),
                        Outcome::Skipped => check.weak(),
                        Outcome::Passed => check,
                    })
                    .selectable(false),
                );
                if !s.reads.is_empty() {
                    let line = match s.outcome {
                        Outcome::Fired => color,
                        _ => theme::text_weak(),
                    };
                    walk_spark(ui, view, &s.reads, line);
                }
                ui.add(
                    egui::Label::new(RichText::new(&s.detail).small().weak())
                        .wrap()
                        .selectable(false),
                );
            });
        });
        if s.reads.is_empty() {
            continue;
        }
        let tab = tab_of(&s.reads);
        let r = ui
            .interact(
                row.response.rect,
                ui.scope_id().with(("rule", i)),
                egui::Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let label = format!("{}: show on the {tab:?} tab", s.check);
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Link, true, &label));
        if r.clicked() {
            go = Some(s.reads.clone());
        }
    }
    go
}

/// The tab showing what a rule reads: Probes and throughput on Network, the rest on System.
fn tab_of(reads: &[verdict::Source]) -> Tab {
    match reads.first() {
        Some(verdict::Source::Metric(m)) if m.section() != Section::Network => Tab::System,
        _ => Tab::Network,
    }
}

/// The stats window of each read series, one column a second, ending where every Round has
/// reported. Latency shares one scale; a loss is a full-height tick in the crit color.
fn walk_spark(ui: &mut Ui, view: &View, reads: &[verdict::Source], line: Color32) {
    use history::Key;
    use verdict::Source;
    let h = view.history;
    let n = h.window_s().max(2) as usize;
    let end = view.now.saturating_sub(h.grace_s());
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 10.0), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    let x = |i: usize| rect.left() + rect.width() * i as f32 / (n - 1) as f32;
    let y = |v: f32| rect.bottom() - rect.height() * v.clamp(0.0, 1.0);
    // A second's newest result, `Some(None)` for a loss; the Metric, `None` for a Probe.
    type Row = (Vec<Option<Option<f32>>>, Option<Metric>);
    let rows: Vec<Row> = reads
        .iter()
        .map(|r| match r {
            Source::Probe(p) => (
                h.by_second(&Key::Probe(h.link_of(p).cloned(), p.clone()), end, n),
                None,
            ),
            // On the Probes' time axis, so a row's spike lines up with the rows above it.
            Source::Metric(m) => (h.by_second(&Key::Metric(*m), end, n), Some(*m)),
        })
        .collect();
    let latency_top = rows
        .iter()
        .filter(|(_, m)| m.is_none())
        .flat_map(|(v, _)| v.iter().flatten().flatten())
        .fold(1.0f32, |a, b| a.max(*b));
    for (values, metric) in &rows {
        let top = match metric {
            Some(m) if m.unit() == model::Unit::Percent => 100.0,
            Some(_) => values
                .iter()
                .flatten()
                .flatten()
                .fold(1.0f32, |a, b| a.max(*b)),
            None => latency_top,
        };
        let mut run: Vec<egui::Pos2> = Vec::new();
        for (i, v) in values.iter().enumerate() {
            match v {
                Some(Some(v)) => run.push(egui::pos2(x(i), y(v / top))),
                Some(None) => {
                    painter.vline(x(i), rect.y_range(), egui::Stroke::new(1.0, theme::crit()));
                }
                None => {}
            }
            if !matches!(v, Some(Some(_))) && !run.is_empty() {
                painter.line(std::mem::take(&mut run), egui::Stroke::new(1.0, line));
            }
        }
        if !run.is_empty() {
            painter.line(run, egui::Stroke::new(1.0, line));
        }
    }
}

/// The latency card's edge: the severity of the top Finding about the network, else OK, so a
/// CPU or memory Finding doesn't mark a healthy network.
fn verdict_edge(view: &View) -> Option<Color32> {
    Some(severity_color(network_severity(view.findings)))
}

/// The worst severity among Findings about the network path, not the machine.
fn network_severity(findings: &[verdict::Finding]) -> Severity {
    use verdict::FaultDomain as D;
    findings
        .iter()
        .filter(|f| !matches!(f.domain, D::Clear | D::LocalLoad | D::Paused | D::Checking))
        .map(|f| f.severity)
        .max()
        .unwrap_or(Severity::Ok)
}

fn dot(ui: &mut Ui, color: Color32, r: f32) {
    let (rect, _) =
        ui.allocate_exact_size(vec2(r * 2.0 + 2.0, r * 2.0 + 2.0), egui::Sense::hover());
    theme::dot(ui.painter(), rect.center(), r, color);
}

fn processes(ui: &mut Ui, rows: &[ProcessRow], sort: &mut ProcessSort) {
    egui::Frame::new()
        .fill(theme::card_fill())
        .corner_radius(10.0)
        .inner_margin(10.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("Top processes").strong());
            if rows.is_empty() {
                ui.label(RichText::new("Sampling…").weak());
                return;
            }
            let impact = impact_scorer(rows);
            let mut sorted: Vec<&ProcessRow> = rows.iter().collect();
            match sort {
                ProcessSort::Impact => sorted.sort_by(|a, b| impact(b).total_cmp(&impact(a))),
                ProcessSort::Cpu => sorted.sort_by(|a, b| b.cpu_pct.total_cmp(&a.cpu_pct)),
                ProcessSort::Memory => sorted.sort_by_key(|r| std::cmp::Reverse(r.memory_bytes)),
            }

            let widths = [0.0, 52.0, 56.0, 72.0, 72.0];
            table_cells(ui, &widths, false, |i, ui| {
                let (label, key) = match i {
                    0 => ("Process", None),
                    1 => ("Impact", Some(ProcessSort::Impact)),
                    2 => ("CPU", Some(ProcessSort::Cpu)),
                    3 => ("Memory", Some(ProcessSort::Memory)),
                    _ => ("Disk", None),
                };
                match key {
                    Some(k) => {
                        let active = *sort == k;
                        let text = if active {
                            format!("{label} ↓")
                        } else {
                            label.to_string()
                        };
                        let rt = RichText::new(text).small();
                        let rt = if active {
                            rt.color(theme::text())
                        } else {
                            rt.weak()
                        };
                        if ui
                            .add(egui::Button::new(rt).frame(false))
                            .on_hover_text(format!("Sort by {label}"))
                            .clicked()
                        {
                            *sort = k;
                        }
                    }
                    None => {
                        ui.label(RichText::new(label).small().weak());
                    }
                }
            });
            for (row, r) in sorted.into_iter().take(8).enumerate() {
                let score = impact(r);
                table_cells(ui, &widths, row % 2 == 1, |i, ui| match i {
                    0 => {
                        ui.add(egui::Label::new(RichText::new(&r.name)).truncate());
                    }
                    1 => impact_bar(ui, score),
                    2 => {
                        ui.label(
                            RichText::new(format!("{:.1}%", r.cpu_pct))
                                .color(theme::level(Section::Cpu, r.cpu_pct / 100.0)),
                        );
                    }
                    3 => {
                        ui.label(size(r.memory_bytes as f64));
                    }
                    _ => {
                        ui.label(format!("{}/s", bytes(r.disk_bps)));
                    }
                });
            }
        });
}

/// Impact is the mean of a process's CPU, memory and disk, each as a share of the busiest
/// process listed, so a disk-heavy sync client ranks beside a CPU-heavy editor.
fn impact_scorer(rows: &[ProcessRow]) -> impl Fn(&ProcessRow) -> f32 {
    let max_cpu = rows.iter().map(|r| r.cpu_pct).fold(1.0, f32::max);
    let max_mem = rows
        .iter()
        .map(|r| r.memory_bytes)
        .max()
        .unwrap_or(1)
        .max(1) as f32;
    let max_disk = rows.iter().map(|r| r.disk_bps).fold(1.0, f64::max);
    move |r| {
        (r.cpu_pct / max_cpu + r.memory_bytes as f32 / max_mem + (r.disk_bps / max_disk) as f32)
            / 3.0
    }
}

fn impact_bar(ui: &mut Ui, score: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(44.0, 8.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 3.0, theme::faint());
    let mut fill = rect;
    fill.set_width(rect.width() * score.clamp(0.0, 1.0));
    ui.painter()
        .rect_filled(fill, 3.0, theme::level(Section::Cpu, score));
}

/// Fixed-width columns so values don't shift as rows change. Width 0 takes the remaining space,
/// left-aligned; every other column is right-aligned.
pub(crate) fn table_cells(
    ui: &mut Ui,
    widths: &[f32],
    stripe: bool,
    cell: impl FnMut(usize, &mut Ui),
) {
    table_cells_of_height(ui, widths, 18.0, stripe, cell);
}

fn table_cells_of_height(
    ui: &mut Ui,
    widths: &[f32],
    height: f32,
    stripe: bool,
    mut cell: impl FnMut(usize, &mut Ui),
) {
    let fixed: f32 = widths.iter().sum();
    let gap = 8.0;
    let flex = (ui.available_width() - fixed - gap * widths.len() as f32).max(40.0);
    let fill = if stripe {
        theme::faint()
    } else {
        Color32::TRANSPARENT
    };
    egui::Frame::new()
        .fill(fill)
        .corner_radius(4.0)
        .inner_margin(egui::Margin::symmetric(4, 1))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for (i, w) in widths.iter().enumerate() {
                    let (width, layout) = if *w == 0.0 {
                        (flex, Layout::left_to_right(Align::Center))
                    } else {
                        (*w, Layout::right_to_left(Align::Center))
                    };
                    ui.allocate_ui_with_layout(vec2(width, height), layout, |ui| {
                        ui.set_width(width);
                        cell(i, ui);
                    });
                }
            });
        });
}

fn table_row(ui: &mut Ui, cells: &[(f32, RichText)], stripe: bool) {
    let widths: Vec<f32> = cells.iter().map(|(w, _)| *w).collect();
    table_cells(ui, &widths, stripe, |i, ui| {
        ui.add(egui::Label::new(cells[i].1.clone()).truncate());
    });
}

fn hop_table(ui: &mut Ui, h: &History, trace: &Probe, name: &str, unsent: Option<String>) {
    // Two traces to one host differ only by the adapter the user chose.
    let on = trace.via.as_ref().map(|a| format!(" · {a}"));
    ui.label(
        RichText::new(format!("Hop trace · {name}{}", on.unwrap_or_default()))
            .color(accent(Section::Latency))
            .strong(),
    );
    let hops = h.hops(trace);
    if hops.is_empty() {
        let why = unsent.unwrap_or("Waiting for replies…".into());
        ui.label(RichText::new(why).weak());
        return;
    }
    let ms = |v: Option<f32>| {
        v.map(|v| {
            if v < 0.5 {
                "<1".into()
            } else {
                format!("{v:.0}")
            }
        })
        .unwrap_or("—".into())
    };
    // One scale for the table, so a spike stands as tall at each Hop it passes through (spec
    // `rules/hop-trace.md`, Latency graph).
    let top = nice_ceiling(
        hops.iter()
            .flat_map(|h| h.rtts.iter().flatten())
            .fold(1.0f32, |a, b| a.max(*b)),
    );
    let window = config::defaults::get().hop_trace.hop_window;
    // The sweep being read, counted back from the newest so it stays under a still pointer as
    // sweeps arrive. Set by whichever row the pointer is on, for every row to mark next frame.
    let reading = egui::Id::unique(("hop-reading", trace));
    let read: Option<usize> = ui.data(|d| d.get_temp(reading));
    let mut now_read = None;
    let cols: [(f32, &str); 7] = [
        (22.0, "#"),
        (0.0, "Host"),
        (40.0, "Loss"),
        (44.0, "Last"),
        (44.0, "Avg"),
        (44.0, "Best"),
        (44.0, "Worst"),
    ];
    table_row(
        ui,
        &cols.map(|(w, h)| (w, RichText::new(h).small().weak())),
        false,
    );
    let silent: Vec<(u8, bool)> = hops.iter().map(|h| (h.ttl, h.addr.is_none())).collect();
    for (i, line) in model::fold_silent_hops(&silent).into_iter().enumerate() {
        let hop = match line {
            model::HopLine::Hop(n) => &hops[n],
            model::HopLine::Silent { from, to } => {
                let weak = |t: String| RichText::new(t).color(theme::text_weak());
                let mut cells = cols.map(|(w, _)| (w, weak(String::new())));
                cells[1].1 = weak(format!("hops {from}–{to} · no reply"));
                table_row(ui, &cells, i % 2 == 1);
                continue;
            }
        };
        let loss_color = if hop.loss >= 0.2 {
            theme::crit()
        } else if hop.loss > 0.0 {
            theme::warn()
        } else {
            theme::text_weak()
        };
        let cells = [
            (22.0, RichText::new(hop.ttl.to_string()).weak()),
            (0.0, RichText::new(host(hop.addr))),
            (
                40.0,
                RichText::new(format!("{:.0}%", hop.loss * 100.0)).color(loss_color),
            ),
            (44.0, RichText::new(ms(hop.last_ms))),
            (44.0, RichText::new(ms(hop.avg_ms))),
            (44.0, RichText::new(ms(hop.best_ms))),
            (44.0, RichText::new(ms(hop.worst_ms))),
        ];
        let widths = cells.each_ref().map(|c| c.0);
        let height = if hop.addr.is_some() { 38.0 } else { 18.0 };
        table_cells_of_height(ui, &widths, height, i % 2 == 1, |c, ui| {
            let label = egui::Label::new(cells[c].1.clone()).truncate();
            if c != 1 || hop.addr.is_none() {
                ui.add(label);
                return;
            }
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                let host = ui.add(label);
                let graph = hop_graph(ui, &hop.rtts, top, window, read);
                // Half the gap to the next row, so crossing it doesn't drop the reading.
                let cell = host.rect.union(graph).expand2(vec2(0.0, 4.0));
                let cell = ui.interact(cell, reading.with(hop.ttl), egui::Sense::hover());
                let age = cell
                    .hover_pos()
                    .and_then(|p| hop_age_at(p.x, graph, hop.rtts.len(), window));
                if let Some(age) = age {
                    now_read = Some(age);
                    cell.on_hover_ui_at_pointer(|ui| hop_values(ui, &hops, age));
                }
            });
        });
    }
    if now_read != read {
        ui.data_mut(|d| match now_read {
            Some(age) => {
                d.insert_temp(reading, age);
            }
            None => d.remove::<usize>(reading),
        });
        ui.ctx().request_repaint();
    }
    ui.label(
        RichText::new(format!("Each graph: last {window} rounds, 0–{top} ms"))
            .small()
            .weak(),
    );
}

/// A Hop's RTT per sweep, the newest at the right edge: a gap where it has none, and a dot for
/// a reply with a gap on both sides. `read` marks the sweep that many back from the newest.
/// Returns where it drew.
fn hop_graph(
    ui: &mut Ui,
    rtts: &[Option<f32>],
    top: f32,
    window: usize,
    read: Option<usize>,
) -> egui::Rect {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    let color = accent(Section::Latency);
    let area = rect.shrink(1.0);
    let step = area.width() / (window.max(2) - 1) as f32;
    let newest = rtts.len().saturating_sub(1);
    let points: Vec<Option<egui::Pos2>> = rtts
        .iter()
        .enumerate()
        .map(|(i, rtt)| {
            rtt.map(|v| {
                egui::pos2(
                    area.right() - (newest - i) as f32 * step,
                    area.bottom() - (v / top).min(1.0) * area.height(),
                )
            })
        })
        .collect();
    for run in points.split(|p| p.is_none()) {
        let run: Vec<egui::Pos2> = run.iter().flatten().copied().collect();
        match run[..] {
            [] => {}
            [dot] => {
                painter.circle_filled(dot, 1.0, color);
            }
            _ => {
                theme::line(ui, rect, run, 1.0, color);
            }
        }
    }
    if let Some(age) = read.filter(|age| *age < rtts.len()) {
        painter.vline(
            area.right() - age as f32 * step,
            rect.y_range(),
            egui::Stroke::new(1.0, theme::text_weak()),
        );
        if let Some(at) = points[newest - age] {
            painter.circle_filled(at, 3.0, color);
        }
    }
    rect
}

/// The tooltip of a hovered Hop graph: every Hop's RTT in the sweep `age` back from the newest,
/// as the other graphs' tooltip lists their lines (`hover_values`).
fn hop_values(ui: &mut Ui, hops: &[history::Hop], age: usize) {
    let when = match age {
        0 => "Latest round".into(),
        1 => "1 round ago".into(),
        _ => format!("{age} rounds ago"),
    };
    ui.label(RichText::new(when).small().weak());
    for hop in hops.iter().filter(|h| h.addr.is_some()) {
        // A timed-out sweep and one that skipped this TTL are both absent, so not "lost".
        let rtt = hop.rtts.iter().rev().nth(age).copied().flatten();
        let rtt = rtt.map_or("—".into(), |v| format!("{v:.0} ms"));
        ui.label(
            RichText::new(format!("{}  {}  {rtt}", hop.ttl, host(hop.addr)))
                .color(accent(Section::Latency)),
        );
    }
}

/// The sweep under `x` in a graph drawn at `rect`, counted back from the newest; `None` left of
/// the oldest one.
fn hop_age_at(x: f32, rect: egui::Rect, sweeps: usize, window: usize) -> Option<usize> {
    let area = rect.shrink(1.0);
    let step = area.width() / (window.max(2) - 1) as f32;
    let age = ((area.right() - x) / step).round().max(0.0) as usize;
    (age < sweeps).then_some(age)
}

/// The smallest of 1, 1.5, 2, 2.5, 5 or 7.5 times a power of ten that is at least `v`, as the
/// Apple apps round, so the scale changes only when the data crosses a round number.
fn nice_ceiling(v: f32) -> f32 {
    let magnitude = 10f32.powf(v.max(1.0).log10().floor());
    [1.0, 1.5, 2.0, 2.5, 5.0, 7.5]
        .into_iter()
        .map(|s| s * magnitude)
        .find(|c| *c >= v)
        .unwrap_or(10.0 * magnitude)
}

/// The Hop's reverse-DNS name with its address, like mtr's `-b`, or the address alone.
fn host(addr: Option<std::net::IpAddr>) -> String {
    static REVERSE_DNS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let Some(a) = addr else {
        return "???".into();
    };
    let lookup = *REVERSE_DNS.get_or_init(|| config::defaults::get().hop_trace.reverse_dns);
    match lookup.then(|| probe::names::name(a)).flatten() {
        Some(name) => format!("{name} ({a})"),
        None => a.to_string(),
    }
}

/// A process's memory to three significant figures, as `412 MB` and `1.6 GB`, so a column of
/// them reads alike; the Verdict's byte rates keep the spec's one decimal.
fn size(b: f64) -> String {
    let (v, unit) = match b {
        b if b >= 1e9 => (b / 1e9, "GB"),
        b if b >= 1e6 => (b / 1e6, "MB"),
        b if b >= 1e3 => (b / 1e3, "KB"),
        b => return format!("{b:.0} B"),
    };
    if v >= 99.95 {
        format!("{v:.0} {unit}")
    } else {
        format!("{v:.1} {unit}")
    }
}

fn format_value(m: Metric, v: f64) -> String {
    match m.unit() {
        Unit::Percent => format!("{v:.0}%"),
        Unit::BytesPerSec => format!("{}/s", bytes(v)),
        Unit::PerSec => format!("{v:.0}/s"),
        Unit::Millis => format!("{v:.1} ms"),
        Unit::Count => format!("{v:.1}"),
    }
}

/// The plotted time range: x runs from -`secs` to 0, where 0 is `now`.
#[derive(Clone, Copy)]
struct Window {
    now: f64,
    secs: f64,
    /// What each point shows when it covers several samples.
    aggregate: model::Aggregate,
}

/// Names the graph aggregate in the plot's top-right corner (spec `rules/graph-aggregate.md`),
/// above the highest point, in the plot's top margin, so it never sits on the newest data.
/// `top` must come from the data: a Text item counts toward the auto-fitted bounds, so placing
/// it at the plot's own top edge grows the axis by the margin every frame, without limit.
fn aggregate_tag(pu: &mut egui_plot::PlotUi, w: Window, top: f64) {
    pu.text(
        egui_plot::Text::new(
            "",
            egui_plot::PlotPoint::new(0.0, top),
            RichText::new(w.aggregate.label()).small(),
        )
        .anchor(egui::Align2::RIGHT_BOTTOM)
        .color(theme::text_weak()),
    );
}

/// The highest value the plot must show: its points and any fixed maximum, never less than 0.
fn data_top<'a>(series: impl Iterator<Item = &'a [Point]>, max: Option<f64>) -> f64 {
    series
        .flatten()
        .filter_map(|p| p.value)
        .chain(max)
        .fold(0.0, f64::max)
}

/// One line per run of adjacent buckets with values: a missing, lost or Paused bucket breaks
/// the line rather than joining across it (spec `rules/history.md`, Drawing).
/// A Section's line pattern as egui_plot draws it.
fn line_style(s: palette::Stroke) -> egui_plot::LineStyle {
    match s {
        palette::Stroke::Solid => egui_plot::LineStyle::Solid,
        palette::Stroke::Dashed => egui_plot::LineStyle::Dashed { length: 6.0 },
        palette::Stroke::Dotted => egui_plot::LineStyle::Dotted { spacing: 4.0 },
    }
}

/// The unbroken stretches of one series, in plot coordinates.
fn runs(pts: &[Point], w: Window) -> Vec<Vec<[f64; 2]>> {
    let mut runs: Vec<Vec<[f64; 2]>> = Vec::new();
    let mut prev: Option<&Point> = None;
    for p in pts {
        let joins = prev.is_some_and(|q| q.value.is_some() && p.at <= q.at + q.w);
        if let Some(v) = p.value {
            if !joins {
                runs.push(Vec::new());
            }
            runs.last_mut().unwrap().push([p.at as f64 - w.now, v]);
        }
        prev = Some(p);
    }
    for xy in &mut runs {
        // A lone bucket draws as a level segment across its width; one point draws nothing.
        if let [[x, y]] = xy[..] {
            let width = pts
                .iter()
                .find(|p| p.at as f64 - w.now == x)
                .map_or(1.0, |p| p.w as f64);
            xy.push([x + width, y]);
        }
    }
    runs
}

/// The halos of a plot's lines, painted into `under`, a slot reserved before the plot: only once
/// it has drawn does its transform say where its lines are.
fn plot_halos<'a>(
    ui: &Ui,
    under: egui::layers::ShapeIdx,
    t: &egui_plot::PlotTransform,
    series: impl Iterator<Item = (Color32, &'a [Point])>,
    w: Window,
) {
    let width = theme::style().line_width;
    let mut shapes = Vec::new();
    for (color, pts) in series {
        for run in runs(pts, w) {
            let points: Vec<egui::Pos2> = run
                .into_iter()
                .map(|xy| t.position_from_point(&xy.into()))
                .collect();
            shapes.extend(theme::line_halo(&points, width, color));
        }
    }
    theme::halo_painter(ui, *t.frame()).set(under, shapes);
}

/// One series as plot lines in the Theme's Style: its width, fill and pattern.
fn to_lines(
    name: &str,
    color: Color32,
    pts: &[Point],
    fill: bool,
    stroke: palette::Stroke,
    w: Window,
) -> Vec<Line<'static>> {
    let st = theme::style();
    runs(pts, w)
        .into_iter()
        .map(|xy| {
            let line = Line::new(name.to_string(), PlotPoints::from(xy))
                .color(color)
                .width(st.line_width)
                .style(line_style(stroke));
            if fill && st.fill_opacity > 0.0 {
                line.fill(0.0).fill_alpha(st.fill_opacity)
            } else {
                line
            }
        })
        .collect()
}

/// Shades Paused buckets as "not measuring", and rings the provisional edge, which can still
/// change (spec `rules/history.md`, Drawing).
fn states<'a>(pu: &mut egui_plot::PlotUi, w: Window, series: impl Iterator<Item = &'a [Point]>) {
    let t = theme::text();
    let mut provisional: Vec<[f64; 2]> = Vec::new();
    let mut paused: Vec<(f64, f64)> = Vec::new();
    for pts in series {
        for p in pts {
            let x = p.at as f64 - w.now;
            if p.state == State::Paused {
                match paused.last_mut() {
                    Some((_, end)) if *end >= x => *end = x + p.w as f64,
                    _ => paused.push((x, x + p.w as f64)),
                }
            } else if p.provisional
                && let Some(v) = p.value
            {
                provisional.push([x, v]);
            }
        }
    }
    for (from, to) in paused {
        pu.span(
            egui_plot::Span::new("", from..=to)
                .fill(gray(t))
                .border_width(0.0),
        );
    }
    if !provisional.is_empty() {
        pu.points(
            egui_plot::Points::new("provisional", provisional)
                .color(theme::text_weak())
                .filled(false)
                .radius(2.5),
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn sparkplot(
    ui: &mut Ui,
    id: &str,
    series: Vec<(&str, Color32, palette::Stroke, Vec<Point>)>,
    max: Option<f64>,
    height: f32,
    fmt: impl Fn(f64) -> String + Clone + 'static,
    w: Window,
    cores: &[f32],
) {
    // Each core now, muted, under the lines (a slot reserved before the plot paints), and the
    // lines in the text color over a card-colored halo, as the Overview's CPU tile draws them.
    let under = ui.painter().add(egui::Shape::Noop);
    let halos = ui.painter().add(egui::Shape::Noop);
    let overlay = !cores.is_empty();
    let series: Vec<_> = if overlay {
        series
            .into_iter()
            .map(|(n, _, st, p)| (n, theme::text(), st, p))
            .collect()
    } else {
        series
    };
    let axis = fmt.clone();
    let mut plot = base_plot(id, height, w)
        .include_y(0.0)
        .y_axis_formatter(move |m, _| axis(m.value));
    if let Some(m) = max {
        plot = plot.include_y(m);
    }
    let shown = plot.show(ui, |pu| {
        unrecorded(pu, w, series.iter().map(|s| s.3.as_slice()));
        states(pu, w, series.iter().map(|s| s.3.as_slice()));
        aggregate_tag(pu, w, data_top(series.iter().map(|s| s.3.as_slice()), max));
        for (name, color, stroke, pts) in &series {
            if overlay {
                for l in to_lines(name, *color, pts, false, palette::Stroke::Solid, w) {
                    pu.line(l.color(theme::card_fill()).width(4.0).allow_hover(false));
                }
            }
            for l in to_lines(name, *color, pts, !overlay, *stroke, w) {
                pu.line(l);
            }
        }
        hover_marker(pu, w, series.iter().map(|s| (s.1, s.3.as_slice())));
        pu.pointer_coordinate().map(|p| p.x)
    });
    let lit = series.iter().map(|s| (s.1, s.3.as_slice()));
    plot_halos(ui, halos, &shown.transform, lit, w);
    if overlay {
        let t = &shown.transform;
        let floor = t
            .position_from_point(&egui_plot::PlotPoint::new(0.0, 0.0))
            .y;
        let full = t
            .position_from_point(&egui_plot::PlotPoint::new(0.0, 100.0))
            .y;
        let x = t.frame().x_range();
        let rect = egui::Rect::from_x_y_ranges(x, full..=floor);
        ui.painter().set(under, muted_core_shapes(rect, cores));
    }
    let lines: Vec<_> = series
        .iter()
        .map(|(n, c, _, p)| (n.to_string(), *c, p.as_slice()))
        .collect();
    hover_values(shown.response, shown.inner, &lines, &[], w, &fmt);
}

/// The value of every line where the pointer is, in a tooltip: what was drawn there, not the
/// pointer's coordinates.
/// A Section's label, except throughput, which names what it measures: the followed Link's.
fn card_title(view: &View, section: Section) -> String {
    if section != Section::Network {
        return section.label().to_string();
    }
    let link = view
        .history
        .followed()
        .and_then(|f| view.links.iter().find(|l| &l.id == f));
    match link {
        Some(l) => format!("Throughput · {}", l.alias),
        None => "Throughput".into(),
    }
}

fn hover_values(
    response: egui::Response,
    x: Option<f64>,
    lines: &[(String, Color32, &[Point])],
    networks: &[(f64, String)],
    w: Window,
    fmt: &dyn Fn(f64) -> String,
) {
    let Some(x) = x.filter(|_| response.hovered()) else {
        return;
    };
    let rows = values_at(lines, x, w.now);
    response.on_hover_ui_at_pointer(|ui| {
        // Which network the lines were measured on there, since one line spans them all.
        let on = networks.iter().rev().find(|(at, _)| *at <= x);
        let when = match on {
            Some((_, name)) => format!("{}  ·  {name}", ago(-x)),
            None => ago(-x),
        };
        ui.label(RichText::new(when).small().weak());
        for (name, color, v) in rows {
            let text = match v {
                Some(Shown::Value(v)) => fmt(v),
                Some(Shown::Lost) => "lost".to_string(),
                Some(Shown::Paused) => "not measuring".to_string(),
                None => "—".to_string(),
            };
            ui.label(RichText::new(format!("{name}  {text}")).color(color));
        }
    });
}

/// Marks where the hover tooltip reads: a guide line at the hovered bucket and a dot on each
/// line at the value it reports.
fn hover_marker<'a>(
    pu: &mut egui_plot::PlotUi,
    w: Window,
    lines: impl Iterator<Item = (Color32, &'a [Point])>,
) {
    let Some(x) = pu
        .pointer_coordinate()
        .filter(|_| pu.response().hovered())
        .map(|p| p.x)
    else {
        return;
    };
    let lines: Vec<_> = lines.collect();
    let Some(Marker { at, dots }) = marker_at(&lines, x, w.now) else {
        return;
    };
    pu.vline(
        egui_plot::VLine::new("", at)
            .color(theme::text_weak())
            .width(1.0)
            .allow_hover(false),
    );
    for (color, [x, y]) in dots {
        pu.points(
            egui_plot::Points::new("", vec![[x, y]])
                .color(color)
                .filled(true)
                .radius(3.5)
                .allow_hover(false),
        );
    }
}

/// Where the hover marker goes: the hovered bucket's start, which is where its vertex is drawn,
/// and a dot per line with a value there.
#[derive(Debug, PartialEq)]
struct Marker {
    at: f64,
    dots: Vec<(Color32, [f64; 2])>,
}

/// The [`Marker`] for pointer `x`, seconds relative to `now`; `None` off the data.
fn marker_at(lines: &[(Color32, &[Point])], x: f64, now: f64) -> Option<Marker> {
    let mut at = None;
    let mut dots = Vec::new();
    for (color, pts) in lines {
        let Some(p) = pts.iter().find(|p| {
            let from = p.at as f64 - now;
            from <= x && x < from + p.w as f64
        }) else {
            continue;
        };
        let from = p.at as f64 - now;
        at.get_or_insert(from);
        if p.state != State::Paused
            && let Some(v) = p.value
        {
            dots.push((*color, [from, v]));
        }
    }
    at.map(|at| Marker { at, dots })
}

/// What one line shows in the bucket under `x` (seconds before now).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Shown {
    Value(f64),
    Lost,
    Paused,
}

/// Each line's bucket covering `x`, seconds relative to `now`; `None` where the line has none.
fn values_at(
    lines: &[(String, Color32, &[Point])],
    x: f64,
    now: f64,
) -> Vec<(String, Color32, Option<Shown>)> {
    lines
        .iter()
        .map(|(name, color, pts)| {
            let p = pts.iter().find(|p| {
                let from = p.at as f64 - now;
                from <= x && x < from + p.w as f64
            });
            let shown = p.map(|p| match (p.state, p.value) {
                (State::Paused, _) => Shown::Paused,
                (_, Some(v)) => Shown::Value(v),
                _ => Shown::Lost,
            });
            (name.clone(), *color, shown)
        })
        .collect()
}

/// "45 s ago", "12 min ago", "3 h ago", "2 d ago".
fn ago(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    match s {
        s if s < 120 => format!("{s} s ago"),
        s if s < 7200 => format!("{} min ago", s / 60),
        s if s < 172_800 => format!("{} h ago", s / 3600),
        s => format!("{} d ago", s / 86_400),
    }
}

fn multiplot(
    ui: &mut Ui,
    id: &str,
    series: &[(String, Color32, Vec<Point>)],
    networks: &[(f64, String)],
    height: f32,
    w: Window,
) {
    let halos = ui.painter().add(egui::Shape::Noop);
    let shown = base_plot(id, height, w)
        .include_y(0.0)
        .y_axis_formatter(|m, _| format!("{:.0} ms", m.value))
        .show(ui, |pu| {
            unrecorded(pu, w, series.iter().map(|s| s.2.as_slice()));
            states(pu, w, series.iter().map(|s| s.2.as_slice()));
            aggregate_tag(pu, w, data_top(series.iter().map(|s| s.2.as_slice()), None));
            for (x, _) in networks.iter().skip(1) {
                pu.vline(
                    egui_plot::VLine::new("Link changed", *x)
                        .color(theme::text_weak())
                        .width(1.0),
                );
            }
            for (i, (name, color, pts)) in series.iter().enumerate() {
                // The first line is the Latency Section's own color, so it takes its pattern.
                let stroke = if i == 0 {
                    theme::style().stroke(Section::Latency)
                } else {
                    palette::Stroke::Solid
                };
                for l in to_lines(name, *color, pts, false, stroke, w) {
                    pu.line(l);
                }
                let lost: Vec<[f64; 2]> = pts
                    .iter()
                    .filter(|p| p.loss.is_some_and(|l| l > 0.0))
                    .map(|p| [p.at as f64 - w.now, 0.0])
                    .collect();
                if !lost.is_empty() {
                    // A tick in `loss` at the bottom (spec `tokens/README.md`, The latency graph).
                    pu.points(
                        egui_plot::Points::new(format!("{name} loss"), lost)
                            .color(theme::loss())
                            .shape(egui_plot::MarkerShape::Up)
                            .filled(true)
                            .radius(3.5),
                    );
                }
            }
            hover_marker(pu, w, series.iter().map(|s| (s.1, s.2.as_slice())));
            pu.pointer_coordinate().map(|p| p.x)
        });
    let lit = series.iter().map(|s| (s.1, s.2.as_slice()));
    plot_halos(ui, halos, &shown.transform, lit, w);
    let lines: Vec<_> = series
        .iter()
        .map(|(n, c, p)| (n.clone(), *c, p.as_slice()))
        .collect();
    hover_values(shown.response, shown.inner, &lines, networks, w, &|v| {
        model::rtt_text(v)
    });
}

/// Shades the part of the window before the first recorded point, so a 24h view of 20 minutes of data reads as such.
fn unrecorded<'a>(
    pu: &mut egui_plot::PlotUi,
    w: Window,
    series: impl Iterator<Item = &'a [Point]>,
) {
    let first = series
        .filter_map(|p| p.first().map(|p| p.at as f64 - w.now))
        .reduce(f64::min)
        .unwrap_or(0.0);
    if first > -w.secs + w.secs * 0.01 {
        pu.span(
            egui_plot::Span::new("", -w.secs..=first)
                .fill(gray(theme::text()))
                .border_width(0.0),
        );
    }
}

/// Time with nothing to draw, not measured or before History began: plain gray, unlabelled.
fn gray(t: Color32) -> Color32 {
    Color32::from_rgba_unmultiplied(t.r(), t.g(), t.b(), 14)
}

/// One id per plot name, so its memory (bounds) can be found again.
fn plot_id(name: &str) -> egui::Id {
    egui::Id::unique(("plot", name))
}

fn base_plot(id: &str, height: f32, w: Window) -> Plot<'static> {
    Plot::new(id.to_owned())
        .id(plot_id(id))
        .include_x(-w.secs)
        .include_x(0.0)
        .height(height)
        .show_axes([false, true])
        .show_grid([false, true])
        .allow_drag(false)
        .allow_zoom(false)
        .allow_scroll(false)
        .allow_boxed_zoom(false)
        .show_background(false)
        .y_axis_min_width(44.0)
        // Room at the top for the aggregate's name, and at the right for the open circle on
        // the newest, still-filling bucket.
        .set_margin_fraction(vec2(0.008, 0.14))
        // The hover tooltip gives each line's value instead (`hover_values`).
        .show_crosshair(false)
        .show_x(false)
        .show_y(false)
}

pub fn severity_dot(s: Severity) -> Color32 {
    severity_color(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::kittest::{NodeT, Queryable};

    #[test]
    fn a_click_reopens_where_it_was_then_goes_to_overview_then_closes() {
        assert_eq!(click(false, Tab::Network), Click::Reopen);
        assert_eq!(click(true, Tab::Network), Click::GoToOverview);
        assert_eq!(click(true, Tab::Overview), Click::Close);
    }

    #[test]
    fn impact_counts_disk_as_a_third_share_beside_cpu_and_memory() {
        let row = |name: &str, cpu_pct, memory_bytes, disk_bps| ProcessRow {
            name: name.into(),
            pid: 0,
            cpu_pct,
            memory_bytes,
            disk_bps,
        };
        let rows = [
            row("code.exe", 20.0, 800 << 20, 0.0),
            row("OneDrive.exe", 12.4, 400 << 20, 3.2e6),
        ];
        let impact = impact_scorer(&rows);
        assert!((impact(&rows[0]) - (1.0 + 1.0 + 0.0) / 3.0).abs() < 1e-6);
        assert!((impact(&rows[1]) - (0.62 + 0.5 + 1.0) / 3.0).abs() < 1e-6);
        assert!(impact(&rows[1]) > impact(&rows[0]));
    }

    #[test]
    fn previewing_a_theme_keeps_the_text_layout_so_the_list_holds_still() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let chosen = config::Appearance::default();
        theme::apply(&ctx, &chosen);
        let before = ctx.style_of(ctx.theme()).text_styles.clone();
        let mut hacker = chosen.clone();
        hacker.theme = config::Themes::both(palette::Preset::Hacker);
        theme::apply_preview(&ctx, &chosen, &hacker);
        assert_eq!(
            ctx.style_of(ctx.theme()).text_styles,
            before,
            "font and size stay the chosen Theme's"
        );
        assert!(theme::style().glow > 0.0, "while Hacker's glow shows");
        theme::apply(&ctx, &hacker);
        assert_ne!(
            ctx.style_of(ctx.theme()).text_styles,
            before,
            "choosing Hacker does change them"
        );
    }

    #[test]
    fn hackers_text_glows_except_on_the_accent() {
        let copies = |preset, on_accent| {
            let ctx = egui::Context::default();
            theme::install(&ctx);
            let appearance = config::Appearance {
                theme: config::Themes::both(preset),
                ..Default::default()
            };
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                theme::apply(ui.ctx(), &appearance);
                let accent_text = ui.ctx().global_style().visuals.selection.stroke.color;
                let color = if on_accent {
                    accent_text
                } else {
                    theme::text()
                };
                ui.colored_label(color, "12 ms");
                theme::glow_text(ui);
            });
            out.textures_delta.clear();
            fn texts(s: &egui::Shape) -> usize {
                match s {
                    egui::Shape::Vec(v) => v.iter().map(texts).sum(),
                    egui::Shape::Text(_) => 1,
                    _ => 0,
                }
            }
            out.shapes.iter().map(|s| texts(&s.shape)).sum::<usize>()
        };
        assert_eq!(copies(palette::Preset::Default, false), 1);
        assert_eq!(copies(palette::Preset::Synthwave84, false), 1);
        assert!(copies(palette::Preset::Hacker, false) > 1);
        assert_eq!(copies(palette::Preset::Hacker, true), 1);
    }

    #[test]
    fn a_plot_keeps_its_axis_however_many_frames_it_draws() {
        let mut h = History::open(None, config::Config::default().history_limits());
        let now = 1_800_000_000;
        fixtures::populate(&mut h, &fixtures::all().remove(2), now);
        let mut config = config::Config::default();
        let mut panel = Panel::default();
        let mut harness = egui_kittest::Harness::builder()
            .with_size(vec2(460.0, 1080.0))
            .allow_missing_glyphs()
            .with_accessibility_check(false)
            .build_ui(|ui| {
                let view = View {
                    history: &h,
                    findings: &[],
                    walk: &[],
                    path: None,
                    diagnostics_off: false,
                    processes: &[],
                    episodes: &[],
                    adapters: &[],
                    links: &[],
                    public: None,
                    now,
                    elevated: false,
                    config_error: None,
                    notice: None,
                    update: None,
                    update_step: &update::Step::Idle,
                    update_checked: 0,
                    updates_managed: false,
                };
                panel.show(ui, &view, &mut config);
            });
        harness.run_steps(300);
        let top = |ctx: &egui::Context| {
            egui_plot::PlotMemory::load(ctx, plot_id("latency")).map(|m| m.bounds().max()[1])
        };
        let ctx = harness.ctx.clone();
        let y = top(&ctx).expect("the latency plot drew");
        // The fixture's slowest reply is about 130 ms; 8% margin on top of that is all.
        assert!(y < 1000.0, "latency axis grew to {y}");
    }

    #[test]
    fn the_verdict_unfolds_its_rules_and_a_rule_opens_its_data() {
        use verdict::{Outcome, Source, Step};
        let h = History::open(None, config::Config::default().history_limits());
        let findings = [Finding {
            rule: None,
            domain: verdict::FaultDomain::Clear,
            severity: Severity::Ok,
            headline: "All clear".into(),
        }];
        let step = |check, reads| Step {
            outcome: Outcome::Passed,
            check,
            detail: "fine".into(),
            reads,
        };
        let walk = [
            step(
                "Gateway reachable",
                vec![Source::Probe("icmp://gateway".parse().unwrap())],
            ),
            step("CPU", vec![Source::Metric(Metric::CpuBusy)]),
        ];
        let mut config = config::Config::default();
        let mut panel = Panel::default();
        {
            let mut harness = egui_kittest::Harness::builder()
                .with_size(vec2(460.0, 400.0))
                .allow_missing_glyphs()
                .with_accessibility_check(false)
                .build_ui(|ui| {
                    let view = View {
                        history: &h,
                        findings: &findings,
                        walk: &walk,
                        path: None,
                        diagnostics_off: false,
                        processes: &[],
                        episodes: &[],
                        adapters: &[],
                        links: &[],
                        public: None,
                        now: 1_800_000_000,
                        elevated: false,
                        config_error: None,
                        notice: None,
                        update: None,
                        update_step: &update::Step::Idle,
                        update_checked: 0,
                        updates_managed: false,
                    };
                    panel.show(ui, &view, &mut config);
                });
            harness.run();
            assert!(harness.query_by_label("Gateway reachable").is_none());
            harness.get_by_label("How the Verdict was reached").click();
            harness.run();
            // The open walk scrolls with the page, so a long one can be read to its end.
            let top = harness.get_by_label("Gateway reachable").rect().top();
            harness.get_by_label("Gateway reachable").scroll_down();
            harness.run();
            assert!(harness.get_by_label("Gateway reachable").rect().top() < top);
            harness.get_by_label("CPU: show on the System tab").click();
            // The CPU card flashes, so the frames never settle.
            harness.run_steps(2);
        }
        assert_eq!(panel.tab, Tab::System);
        assert!(panel.walk_open);
        assert!(panel.focused_section(Section::Cpu));
        assert!(!panel.focused_section(Section::Memory));
    }

    /// The Panel's actions after clicking Sign in, if it shows it.
    fn sign_in_clicked(domain: verdict::FaultDomain) -> Vec<Action> {
        let h = History::open(None, config::Config::default().history_limits());
        let findings = [Finding {
            rule: None,
            domain,
            severity: Severity::Warn,
            headline: "This network wants you to sign in".into(),
        }];
        let view = |h| View {
            history: h,
            findings: &findings,
            walk: &[],
            path: None,
            diagnostics_off: false,
            processes: &[],
            episodes: &[],
            adapters: &[],
            links: &[],
            public: None,
            now: 1_800_000_000,
            elevated: false,
            config_error: None,
            notice: None,
            update: None,
            update_step: &update::Step::Idle,
            update_checked: 0,
            updates_managed: false,
        };
        let actions = std::cell::RefCell::new(Vec::new());
        let mut config = config::Config::default();
        let mut panel = Panel::default();
        let mut harness = egui_kittest::Harness::builder()
            .with_size(vec2(460.0, 900.0))
            .allow_missing_glyphs()
            .with_accessibility_check(false)
            .build_ui(|ui| {
                actions
                    .borrow_mut()
                    .extend(panel.show(ui, &view(&h), &mut config))
            });
        harness.run_steps(2);
        if let Some(link) = harness.query_by_label("Sign in") {
            link.click();
            harness.run_steps(2);
        }
        drop(harness);
        actions.into_inner()
    }

    #[test]
    fn a_captive_portal_finding_offers_sign_in() {
        let portal = sign_in_clicked(verdict::FaultDomain::CaptivePortal);
        assert!(portal.contains(&Action::SignIn), "{portal:?}");
        assert!(!sign_in_clicked(verdict::FaultDomain::Isp).contains(&Action::SignIn));
    }

    /// Settings → Updates alone, at `step` with `offer`, after clicking `click` if given.
    fn updates_after(
        step: update::Step,
        offer: Option<update::Offer>,
        click: Option<&str>,
        expect: &str,
    ) -> settings::Asked {
        let h = History::open(None, config::Config::default().history_limits());
        let asked = std::cell::RefCell::new(settings::Asked::default());
        let mut harness = egui_kittest::Harness::builder()
            .allow_missing_glyphs()
            .with_size(vec2(420.0, 300.0))
            .build_ui(|ui| {
                let view = View {
                    history: &h,
                    findings: &[],
                    walk: &[],
                    path: None,
                    diagnostics_off: false,
                    processes: &[],
                    episodes: &[],
                    adapters: &[],
                    links: &[],
                    public: None,
                    now: 0,
                    elevated: false,
                    config_error: None,
                    notice: None,
                    update: offer.as_ref(),
                    update_step: &step,
                    update_checked: 0,
                    updates_managed: false,
                };
                updates::section(ui, &view, &mut asked.borrow_mut());
            });
        harness.step();
        harness.get_by_label(expect);
        if let Some(c) = click {
            harness.get_by_label(c).click();
            harness.step();
        }
        drop(harness);
        asked.into_inner()
    }

    fn offer() -> update::Offer {
        update::Offer {
            version: "8.1.0".into(),
            prerelease: false,
            page: "https://github.com/reconbot/blinkengraphs-win/releases/tag/v8.1.0".into(),
            msi: "blinkengraphs-8.1.0-x64.msi".into(),
            url: "https://github.com/x.msi".into(),
            sha256: "0".repeat(64),
            size: 10 << 20,
            notes: vec![update::Notes {
                version: "8.1.0".into(),
                groups: vec![update::Group {
                    title: "Features".into(),
                    items: vec!["A graph under each Hop".into()],
                }],
            }],
        }
    }

    #[test]
    fn settings_says_up_to_date_when_a_check_finds_nothing() {
        updates_after(update::Step::Newest, None, None, "You're up to date.");
    }

    /// The Overview with `offer` at `step`: the actions a click on `click` asked for, whether
    /// the change log shows after it, and where the CPU tile under the offer sits.
    fn overview_offer(
        step: update::Step,
        offer: Option<update::Offer>,
        click: Option<&str>,
    ) -> (Vec<Action>, bool, f32) {
        let mut h = History::open(None, config::Config::default().history_limits());
        let now = 1_800_000_000;
        fixtures::populate(&mut h, &fixtures::all().remove(2), now);
        let mut config = config::Config::default();
        let mut panel = Panel::default();
        let actions = std::cell::RefCell::new(Vec::new());
        let mut harness = egui_kittest::Harness::builder()
            .with_size(vec2(460.0, 1080.0))
            .allow_missing_glyphs()
            .with_accessibility_check(false)
            .build_ui(|ui| {
                let view = View {
                    history: &h,
                    findings: &[],
                    walk: &[],
                    path: None,
                    diagnostics_off: false,
                    processes: &[],
                    episodes: &[],
                    adapters: &[],
                    links: &[],
                    public: None,
                    now,
                    elevated: false,
                    config_error: None,
                    notice: None,
                    update: offer.as_ref(),
                    update_step: &step,
                    update_checked: now,
                    updates_managed: false,
                };
                actions
                    .borrow_mut()
                    .extend(panel.show(ui, &view, &mut config));
            });
        harness.run_steps(3);
        if let Some(c) = click {
            harness.get_by_label(c).click();
            harness.run_steps(3);
        }
        let log = harness.query_by_label("A graph under each Hop").is_some();
        let below = harness.get_by_label("CPU").rect().top();
        drop(harness);
        (actions.into_inner(), log, below)
    }

    #[test]
    fn the_overview_offers_an_update_and_unfolds_its_change_log() {
        let (_, log, folded) = overview_offer(update::Step::Idle, Some(offer()), None);
        assert!(!log);
        let (actions, log, unfolded) =
            overview_offer(update::Step::Idle, Some(offer()), Some("What's new ⌄"));
        assert!(log && actions.is_empty());
        assert!(unfolded > folded);
        let (actions, ..) = overview_offer(
            update::Step::Idle,
            Some(offer()),
            Some("Update and restart"),
        );
        assert!(actions.contains(&Action::InstallUpdate), "{actions:?}");
        let (_, _, none) = overview_offer(update::Step::Idle, None, None);
        assert!(none < folded, "no offer takes no room");
    }

    fn working() -> [update::Step; 5] {
        [
            update::Step::Checking,
            update::Step::Downloading {
                got: 0,
                size: 10 << 20,
            },
            update::Step::Downloading {
                got: 10 << 20,
                size: 10 << 20,
            },
            update::Step::Verifying,
            update::Step::Installing,
        ]
    }

    #[test]
    fn an_update_s_progress_moves_nothing_on_the_overview() {
        let (_, _, idle) = overview_offer(update::Step::Idle, Some(offer()), None);
        for step in working() {
            let at = overview_offer(step.clone(), Some(offer()), None).2;
            assert_eq!(at, idle, "{step:?}");
        }
    }

    #[test]
    fn neither_a_check_nor_its_result_moves_anything_in_settings() {
        let h = History::open(None, config::Config::default().history_limits());
        let end = |step: update::Step, offer: Option<update::Offer>| {
            let bottom = std::cell::Cell::new(0.0);
            let mut harness = egui_kittest::Harness::builder()
                .allow_missing_glyphs()
                .with_size(vec2(420.0, 400.0))
                .build_ui(|ui| {
                    let view = View {
                        history: &h,
                        findings: &[],
                        walk: &[],
                        path: None,
                        diagnostics_off: false,
                        processes: &[],
                        episodes: &[],
                        adapters: &[],
                        links: &[],
                        public: None,
                        now: 100,
                        elevated: false,
                        config_error: None,
                        notice: None,
                        update: offer.as_ref(),
                        update_step: &step,
                        update_checked: 40,
                        updates_managed: false,
                    };
                    updates::section(ui, &view, &mut settings::Asked::default());
                    bottom.set(ui.cursor().top());
                });
            harness.run_steps(3);
            drop(harness);
            bottom.get()
        };
        let idle = end(update::Step::Idle, None);
        let failed = update::Step::Failed {
            during: update::Stage::Check,
            error: "a reason far too long for one line of the Panel, so it is cut short".into(),
        };
        for step in [update::Step::Checking, update::Step::Newest, failed] {
            assert_eq!(end(step.clone(), None), idle, "{step:?}");
        }
        let idle = end(update::Step::Idle, Some(offer()));
        for step in working() {
            assert_eq!(end(step.clone(), Some(offer())), idle, "{step:?}");
        }
    }

    #[test]
    fn an_offer_is_one_update_and_restart_button() {
        let asked = updates_after(
            update::Step::Idle,
            Some(offer()),
            Some("Update and restart"),
            "blinkengraphs 8.1.0 is available",
        );
        assert!(asked.install_update);
    }

    #[test]
    fn a_download_shows_its_megabytes_and_can_be_cancelled() {
        let asked = updates_after(
            update::Step::Downloading {
                got: 3 << 20,
                size: 10 << 20,
            },
            Some(offer()),
            Some("Cancel"),
            "Downloading 8.1.0… 3.0 MB of 10.0 MB",
        );
        assert!(asked.cancel_update);
        assert!(!asked.install_update);
    }

    #[test]
    fn an_update_that_is_still_checking_can_be_cancelled() {
        let (actions, ..) = overview_offer(update::Step::Checking, Some(offer()), Some("Cancel"));
        assert!(actions.contains(&Action::CancelUpdate), "{actions:?}");
    }

    #[test]
    fn a_failed_install_says_why_and_tries_again() {
        let asked = updates_after(
            update::Step::Failed {
                during: update::Stage::Install,
                error: "the signature didn't match".into(),
            },
            Some(offer()),
            Some("Try again"),
            "the signature didn't match",
        );
        assert!(asked.install_update);
    }

    #[test]
    fn checking_disables_check_for_updates() {
        let h = History::open(None, config::Config::default().history_limits());
        let mut harness = egui_kittest::Harness::builder()
            .allow_missing_glyphs()
            .build_ui(|ui| {
                let view = View {
                    history: &h,
                    findings: &[],
                    walk: &[],
                    path: None,
                    diagnostics_off: false,
                    processes: &[],
                    episodes: &[],
                    adapters: &[],
                    links: &[],
                    public: None,
                    now: 0,
                    elevated: false,
                    config_error: None,
                    notice: None,
                    update: None,
                    update_step: &update::Step::Checking,
                    update_checked: 0,
                    updates_managed: false,
                };
                updates::section(ui, &view, &mut settings::Asked::default());
            });
        harness.step();
        harness.get_by_label("Checking for updates…");
        assert!(
            harness
                .get_by_label("Check for updates")
                .accesskit_node()
                .is_disabled()
        );
    }

    #[test]
    fn clicking_an_overview_graph_opens_its_tab() {
        let mut h = History::open(None, config::Config::default().history_limits());
        let now = 1_800_000_000;
        fixtures::populate(&mut h, &fixtures::all().remove(2), now);
        let mut config = config::Config::default();
        let panel = std::cell::RefCell::new(Panel::default());
        let mut harness = egui_kittest::Harness::builder()
            .with_size(vec2(460.0, 1080.0))
            .allow_missing_glyphs()
            .with_accessibility_check(false)
            .build_ui(|ui| {
                let view = View {
                    history: &h,
                    findings: &[],
                    walk: &[],
                    path: None,
                    diagnostics_off: false,
                    processes: &[],
                    episodes: &[],
                    adapters: &[],
                    links: &[],
                    public: None,
                    now,
                    elevated: false,
                    config_error: None,
                    notice: None,
                    update: None,
                    update_step: &update::Step::Idle,
                    update_checked: 0,
                    updates_managed: false,
                };
                panel.borrow_mut().show(ui, &view, &mut config);
            });
        harness.run();
        harness.get_by_label("CPU").click();
        harness.run();
        assert_eq!(panel.borrow().tab, Tab::System);
        panel.borrow_mut().tab = Tab::Overview;
        harness.run();
        harness.get_by_label("Latency").click();
        harness.run();
        assert_eq!(panel.borrow().tab, Tab::Network);
    }

    #[test]
    fn the_overview_fits_its_content_whatever_the_window_s_height() {
        let mut h = History::open(None, config::Config::default().history_limits());
        let now = 1_800_000_000;
        fixtures::populate(&mut h, &fixtures::all().remove(2), now);
        let fit = |height: f32| {
            let mut config = config::Config::default();
            let mut panel = Panel::default();
            let mut harness = egui_kittest::Harness::builder()
                .with_size(vec2(460.0, height))
                .allow_missing_glyphs()
                .with_accessibility_check(false)
                .build_ui(|ui| {
                    let view = View {
                        history: &h,
                        findings: &[],
                        walk: &[],
                        path: None,
                        diagnostics_off: false,
                        processes: &[],
                        episodes: &[],
                        adapters: &[],
                        links: &[],
                        public: None,
                        now,
                        elevated: false,
                        config_error: None,
                        notice: None,
                        update: None,
                        update_step: &update::Step::Idle,
                        update_checked: 0,
                        updates_managed: false,
                    };
                    panel.show(ui, &view, &mut config);
                });
            harness.run_steps(4);
            drop(harness);
            panel.fit_height().expect("drawn")
        };
        let (tall, short) = (fit(1400.0), fit(300.0));
        assert!(
            tall < 1400.0,
            "{tall}: the Overview ends well short of a tall window"
        );
        assert!(
            short > 300.0,
            "{short}: a short window scrolls, its content still measured"
        );
        assert!((tall - short).abs() < 1.0, "{tall} vs {short}");
    }

    #[test]
    fn process_memory_reads_to_three_figures() {
        assert_eq!(size(412e6), "412 MB");
        assert_eq!(size(820e6), "820 MB");
        assert_eq!(size(1.6e9), "1.6 GB");
        assert_eq!(size(267e6), "267 MB");
        assert_eq!(size(12.4e6), "12.4 MB");
    }

    #[test]
    fn the_pin_keeps_the_panel_open_until_clicked_again() {
        let mut h = History::open(None, config::Config::default().history_limits());
        let now = 1_800_000_000;
        fixtures::populate(&mut h, &fixtures::all().remove(2), now);
        let mut config = config::Config::default();
        let panel = std::cell::RefCell::new(Panel::default());
        let mut harness = egui_kittest::Harness::builder()
            .with_size(vec2(460.0, 1080.0))
            .allow_missing_glyphs()
            .with_accessibility_check(false)
            .build_ui(|ui| {
                let view = View {
                    history: &h,
                    findings: &[],
                    walk: &[],
                    path: None,
                    diagnostics_off: false,
                    processes: &[],
                    episodes: &[],
                    adapters: &[],
                    links: &[],
                    public: None,
                    now,
                    elevated: false,
                    config_error: None,
                    notice: None,
                    update: None,
                    update_step: &update::Step::Idle,
                    update_checked: 0,
                    updates_managed: false,
                };
                panel.borrow_mut().show(ui, &view, &mut config);
            });
        harness.run();
        harness.get_by_label("Pin open").click();
        harness.run();
        assert!(panel.borrow().pinned);
        harness.get_by_label("Pin open").click();
        harness.run();
        assert!(!panel.borrow().pinned);
    }

    #[test]
    fn hovering_reads_each_line_where_the_pointer_is() {
        let p = |at, state, value| Point {
            at,
            w: 15,
            state,
            value,
            loss: Some(0.0),
            provisional: false,
        };
        let a = [
            p(970, State::Value, Some(12.0)),
            p(985, State::Paused, None),
        ];
        let b = [p(970, State::Lost, None)];
        let lines = [
            ("a".to_string(), Color32::RED, &a[..]),
            ("b".to_string(), Color32::BLUE, &b[..]),
        ];
        let at = |x| {
            values_at(&lines, x, 1000.0)
                .into_iter()
                .map(|r| r.2)
                .collect::<Vec<_>>()
        };
        assert_eq!(at(-25.0), [Some(Shown::Value(12.0)), Some(Shown::Lost)]);
        assert_eq!(at(-10.0), [Some(Shown::Paused), None]);
        let marks = [(Color32::RED, &a[..]), (Color32::BLUE, &b[..])];
        assert_eq!(
            marker_at(&marks, -25.0, 1000.0),
            Some(Marker {
                at: -30.0,
                dots: vec![(Color32::RED, [-30.0, 12.0])]
            })
        );
        assert_eq!(
            marker_at(&marks, -10.0, 1000.0),
            Some(Marker {
                at: -15.0,
                dots: vec![]
            })
        );
        assert_eq!(marker_at(&marks, -50.0, 1000.0), None);
        assert_eq!(ago(25.4), "25 s ago");
        assert_eq!(ago(3600.0), "60 min ago");
    }

    #[test]
    fn a_probe_is_one_line_across_links_with_results_in_range() {
        let mut h = History::open(None, config::Config::default().history_limits());
        let probe: Probe = "icmp://1.1.1.1".parse().unwrap();
        let link = |luid| LinkId {
            luid,
            gateway: None,
            gateway_mac: None,
        };
        let now = 1_800_000_000;
        let mut rec = |l, at| {
            h.set_followed(Some(link(l)), at);
            h.record_probe(&model::ProbeResult {
                probe: probe.clone(),
                at,
                rtt_ms: Some(10.0),
            })
        };
        rec(1, now - 600);
        rec(2, now - 5);
        let view = View {
            history: &h,
            findings: &[],
            walk: &[],
            path: None,
            diagnostics_off: false,
            processes: &[],
            episodes: &[],
            adapters: &[],
            links: &[],
            public: None,
            now,
            elevated: false,
            config_error: None,
            notice: None,
            update: None,
            update_step: &update::Step::Idle,
            update_checked: 0,
            updates_managed: false,
        };
        let mut panel = Panel::default();
        let drawn = panel.drawn_latency_lines(&view, &config::Config::default(), true);
        assert_eq!(drawn.len(), 1);
        assert_eq!(drawn[0].named, None);
        assert_eq!(drawn[0].link, Some(link(2)));
        // Over the hour, the Probe is still one line, across both Links.
        panel.range = Range::Hour;
        let drawn = panel.drawn_latency_lines(&view, &config::Config::default(), true);
        assert_eq!(drawn.len(), 1);
        let ats: Vec<u64> = drawn[0].points.iter().map(|g| g.at).collect();
        assert!(
            ats.contains(&(now - 600)) && ats.contains(&(now - 15)),
            "{ats:?}"
        );
        // A picked Link draws its own results alone.
        panel.link = Some(link(1));
        let drawn = panel.drawn_latency_lines(&view, &config::Config::default(), true);
        assert_eq!(drawn.len(), 1);
        assert_eq!(drawn[0].named, Some(link(1)));
    }

    /// ADR 0030: a refused Probe reads "not sent" everywhere, and no readout gives it a loss.
    #[test]
    fn a_refused_probe_reads_not_sent_and_no_loss() {
        let config = config::Config::default();
        let mut h = History::open(None, config.history_limits());
        let now = 1_800_000_000;
        let probe = meters::latency_probe(&config).unwrap();
        h.record_denied(None, &probe, now);
        let view = View {
            history: &h,
            findings: &[],
            walk: &[],
            path: None,
            diagnostics_off: false,
            processes: &[],
            episodes: &[],
            adapters: &[],
            links: &[],
            public: None,
            now,
            elevated: false,
            config_error: None,
            notice: None,
            update: None,
            update_step: &update::Step::Idle,
            update_checked: 0,
            updates_managed: false,
        };
        let panel = Panel::default();
        let all = [Series::Latency, Series::Loss];
        let harness = egui_kittest::Harness::builder()
            .with_size(vec2(460.0, 400.0))
            .allow_missing_glyphs()
            .build_ui(|ui| panel.latency_card(ui, &view, &config, true, &all));
        harness.get_by_label("not sent");
        harness.get_by_label("●  icmp Cloudflare IPv4  not sent");
        assert!(harness.query_by_label_contains("% loss").is_none());
    }

    #[test]
    fn silent_hops_in_a_row_show_as_one_row() {
        let mut h = History::open(None, config::Config::default().history_limits());
        let trace: Probe = "trace://1.1.1.1".parse().unwrap();
        for (ttl, addr) in [
            (1, Some("192.168.1.1")),
            (2, None),
            (3, None),
            (4, Some("1.1.1.1")),
        ] {
            h.record_hop(&model::HopResult {
                trace: trace.clone(),
                at: 100,
                ttl,
                addr: addr.map(|a| a.parse().unwrap()),
                rtt_ms: addr.map(|_| 1.0),
                reached: ttl == 4,
            });
        }
        let harness = egui_kittest::Harness::builder()
            .with_size(vec2(460.0, 400.0))
            .allow_missing_glyphs()
            .build_ui(|ui| hop_table(ui, &h, &trace, "icmp 1.1.1.1", None));
        harness.get_by_label("hops 2–3 · no reply");
        assert!(
            harness.query_by_label("2").is_none(),
            "silent hop 2 drew its own row"
        );
    }

    /// Each row is its address with its graph under it, inside the Panel's narrowest table.
    #[test]
    fn a_hop_table_fits_the_panel() {
        let mut h = History::open(None, config::Config::default().history_limits());
        let trace: Probe = "trace://1.1.1.1".parse().unwrap();
        for at in 100..160 {
            h.record_hop(&model::HopResult {
                trace: trace.clone(),
                at,
                ttl: 1,
                addr: Some("1.1.1.1".parse().unwrap()),
                rtt_ms: Some(if at == 130 { 38.0 } else { 8.0 }),
                reached: true,
            });
        }
        let harness = egui_kittest::Harness::builder()
            .with_size(vec2(380.0, 200.0))
            .allow_missing_glyphs()
            .build_ui(|ui| hop_table(ui, &h, &trace, "icmp 1.1.1.1", None));
        harness.get_by_label("Each graph: last 60 rounds, 0–50 ms");
        assert!(harness.get_by_label("Worst").rect().right() <= 380.0);
    }

    /// Hovering one Hop's graph reads the same sweep on every Hop.
    #[test]
    fn hovering_a_hop_reads_every_hop() {
        let mut h = History::open(None, config::Config::default().history_limits());
        let trace: Probe = "trace://1.1.1.1".parse().unwrap();
        // Documentation addresses (RFC 5737), which no resolver names: some networks name 10.0.0.1.
        for at in 100..160 {
            for ttl in 1..=2u8 {
                h.record_hop(&model::HopResult {
                    trace: trace.clone(),
                    at,
                    ttl,
                    addr: Some(format!("192.0.2.{ttl}").parse().unwrap()),
                    rtt_ms: Some(ttl as f32 * 10.0),
                    reached: ttl == 2,
                });
            }
        }
        let mut harness = egui_kittest::Harness::builder()
            .with_size(vec2(460.0, 300.0))
            .allow_missing_glyphs()
            .build_ui(|ui| hop_table(ui, &h, &trace, "icmp 1.1.1.1", None));
        harness.get_by_label("Each graph: last 60 rounds, 0–20 ms");
        let host = harness.get_by_label("192.0.2.1").rect();
        harness.hover_at(host.left_center() + vec2(60.0, 14.0));
        harness.run_steps(6);
        harness.get_by_label_contains("rounds ago");
        harness.get_by_label("1  192.0.2.1  10 ms");
        harness.get_by_label("2  192.0.2.2  20 ms");
        harness.hover_at(egui::pos2(450.0, 295.0));
        harness.run_steps(3);
        assert!(harness.query_by_label_contains("rounds ago").is_none());
    }

    #[test]
    fn a_hop_reading_is_the_nearest_sweep() {
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), vec2(120.0, 18.0));
        assert_eq!(hop_age_at(119.0, rect, 60, 60), Some(0));
        assert_eq!(hop_age_at(1.0, rect, 60, 60), Some(59));
        assert_eq!(
            hop_age_at(1.0, rect, 10, 60),
            None,
            "before the oldest sweep"
        );
    }

    #[test]
    fn the_hop_scale_is_a_round_number() {
        for (v, top) in [
            (1.0, 1.0),
            (9.0, 10.0),
            (38.0, 50.0),
            (61.0, 75.0),
            (100.0, 100.0),
        ] {
            assert_eq!(nice_ceiling(v), top);
        }
    }

    #[test]
    fn a_link_no_longer_up_is_named_after_its_adapter() {
        let up = Link {
            id: LinkId {
                luid: 7,
                gateway: Some("192.168.1.1".parse().unwrap()),
                gateway_mac: Some([1, 2, 3, 4, 5, 6]),
            },
            alias: "Wi-Fi".into(),
            kind: model::LinkKind::WiFi,
            index_v4: 1,
            index_v6: 1,
            source_v4: None,
            source_v6: None,
            default_route: true,
        };
        let before = LinkId {
            gateway_mac: None,
            ..up.id.clone()
        };
        let gone = LinkId {
            luid: 9,
            ..before.clone()
        };
        let links = [up.clone()];
        assert_eq!(link_alias(&up.id, &links), "Wi-Fi");
        assert_eq!(link_alias(&before, &links), "Wi-Fi (earlier)");
        assert_eq!(link_alias(&gone, &links), "earlier network");
    }

    #[test]
    fn a_picked_link_s_throughput_is_its_own() {
        let l = LinkId {
            luid: 2,
            gateway: None,
            gateway_mac: None,
        };
        let mut p = Panel::default();
        assert_eq!(p.metric_key(Metric::NetDown), Key::Metric(Metric::NetDown));
        p.link = Some(l.clone());
        assert_eq!(
            p.metric_key(Metric::NetUp),
            Key::LinkMetric(l, Metric::NetUp)
        );
        assert_eq!(p.metric_key(Metric::CpuBusy), Key::Metric(Metric::CpuBusy));
    }

    #[test]
    fn public_address_lines_follow_the_spec() {
        use probe::public::{Reading, Source};
        let a = |s: &str| s.parse().unwrap();
        let agree = Reading::Agree {
            address: a("198.51.100.7"),
            asn: Some("64500".into()),
        };
        assert_eq!(
            public_line(false, &agree),
            ("198.51.100.7 · AS64500".into(), false)
        );
        let differ = Reading::Differ {
            dns: a("198.51.100.7"),
            https: a("203.0.113.9"),
            asn: None,
        };
        assert_eq!(
            public_line(false, &differ),
            (
                "DNS 198.51.100.7, HTTPS 203.0.113.9: different paths out".into(),
                true
            )
        );
        assert_eq!(
            public_line(true, &Reading::Nat64(a("198.51.100.7"))),
            ("IPv6-only network with NAT64".into(), false)
        );
        assert_eq!(
            public_line(true, &Reading::None),
            ("No IPv6 internet".into(), false)
        );
        let single = Reading::Single {
            address: a("2001:db8::1"),
            source: Source::Dns,
            asn: None,
        };
        assert_eq!(
            public_line(true, &single),
            ("2001:db8::1 (DNS only)".into(), false)
        );
    }

    #[test]
    fn reselecting_the_open_tab_scrolls_to_top() {
        let mut p = Panel::default();
        p.select(Tab::Network);
        assert!(!p.scroll_to_top);
        p.select(Tab::Network);
        assert!(p.scroll_to_top);
    }

    /// The Overview over `replies`, ms per Probe, and `path`.
    fn overview_of(
        config: config::Config,
        replies: &[(&str, f32)],
        path: Option<path::Path>,
    ) -> egui_kittest::Harness<'static> {
        let mut config = config;
        let now = 1_800_000_000;
        let mut h = History::open(None, config.history_limits());
        for (url, rtt) in replies {
            h.record_probe(&model::ProbeResult {
                probe: url.parse().unwrap(),
                at: now - 1,
                rtt_ms: Some(*rtt),
            });
        }
        let mut panel = Panel::default();
        let mut harness = egui_kittest::Harness::builder()
            .with_size(vec2(460.0, 1080.0))
            .allow_missing_glyphs()
            .with_accessibility_check(false)
            .build_ui(move |ui| {
                let view = View {
                    history: &h,
                    findings: &[],
                    walk: &[],
                    path: path.as_ref(),
                    diagnostics_off: false,
                    processes: &[],
                    episodes: &[],
                    adapters: &[],
                    links: &[],
                    public: None,
                    now,
                    elevated: false,
                    config_error: None,
                    notice: None,
                    update: None,
                    update_step: &update::Step::Idle,
                    update_checked: 0,
                    updates_managed: false,
                };
                panel.show(ui, &view, &mut config);
            });
        harness.run();
        harness
    }

    #[test]
    fn the_overview_draws_the_path_it_is_given_and_none_without() {
        let stat = verdict::path::Stat {
            rtt_ms: Some(14.0),
            loss: Some(0.0),
        };
        let ignores = verdict::path::Stat {
            rtt_ms: None,
            loss: None,
        };
        let stop = |kind, stat| verdict::path::Stop {
            kind,
            stat,
            severity: Severity::Ok,
            hop: None,
        };
        let path = path::Path {
            target: "icmp://1.1.1.1".parse().unwrap(),
            stops: vec![
                stop(path::Kind::Device, None),
                stop(path::Kind::Gateway, Some(ignores)),
                stop(path::Kind::Target, Some(stat)),
            ],
        };
        let own = [("icmp://1.0.0.1", 5.0)];
        let h = overview_of(config::Config::default(), &own, Some(path));
        assert!(h.query_by_label("This PC").is_some());
        assert!(h.query_by_label("14 ms  0%").is_some());
        assert!(h.query_by_label("ignores ping").is_some());
        let h = overview_of(config::Config::default(), &own, None);
        assert!(h.query_by_label("This PC").is_none());
    }

    #[test]
    fn the_latency_tile_reads_the_probe_on_the_latency_meter() {
        let mut config = config::Config::default();
        for m in &mut config.diagnostics.members {
            m.row.options.meter = Some(vec![]);
        }
        let mut own = config::Row::new("icmp://1.1.1.9".parse().unwrap());
        own.options.meter = Some(vec!["latency".into()]);
        own.options.graph = Some(vec![]);
        config.groups[0].probes.push(own);
        let replies = [("icmp://1.1.1.1", 14.0), ("icmp://1.1.1.9", 37.0)];
        let h = overview_of(config, &replies, None);
        assert!(h.query_by_label("37 ms").is_some());
    }
}
