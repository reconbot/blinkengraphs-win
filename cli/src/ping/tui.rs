//! The full-screen `ping`: the graph above the hops when the console is tall enough, beside
//! them when it is wide enough, else one at a time with Tab.

use super::{
    Options, Round, Targets, View,
    log::Record,
    stats::{Column, Host, Kind, Stats, named},
};
use ratatui::{
    Frame,
    crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    symbols::Marker,
    text::{Line, Span},
    widgets::{Axis, Block, Chart, Dataset, GraphType, LegendPosition, Paragraph, Row, Table},
};
use std::{
    cell::Cell,
    collections::VecDeque,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

/// Below this many rows the two panes don't stack; below this many columns they don't sit side
/// by side.
const TALL: u16 = 24;
const WIDE: u16 = 140;

const COLORS: [Color; 8] = [
    Color::Cyan,
    Color::Yellow,
    Color::Magenta,
    Color::Green,
    Color::LightBlue,
    Color::LightRed,
    Color::White,
    Color::LightGreen,
];

pub struct State {
    pub hosts: Vec<(u64, Host)>,
    pub selected: usize,
    pub columns: Vec<Column>,
    /// The `--columns` given, then [`Column::SETS`]; `c` steps through them.
    column_sets: Vec<Vec<Column>>,
    column_set: usize,
    pub view: View,
    pub paused: bool,
    /// The host being typed after `a`.
    pub input: Option<String>,
    /// Why the host typed last wasn't added.
    pub problem: Option<String>,
    /// The kind a bare host gets.
    kind: Kind,
    pub window: f64,
    /// Seconds of results each host keeps.
    memory: f64,
    /// When the newest round was sent, in seconds since the Unix epoch.
    pub now: f64,
    /// Where the graph ends when scrolled back in time; `None` follows `now`.
    pub until: Option<f64>,
    next_id: u64,
    /// The records of this run and those replayed from `--log`, oldest first.
    pub log: VecDeque<Record>,
    /// The log replaces the graph and the hops.
    pub log_shown: bool,
    /// The first record on screen; `None` follows the newest.
    pub log_top: Option<usize>,
    /// How many records the log view showed last, for paging.
    log_rows: Cell<usize>,
}

impl State {
    pub fn new(o: &Options, hosts: Vec<(u64, Host)>) -> State {
        let mut column_sets = vec![o.columns.clone()];
        for s in Column::SETS {
            if !column_sets.iter().any(|c| c == s) {
                column_sets.push(s.to_vec());
            }
        }
        let now = hosts
            .iter()
            .filter_map(|(_, h)| h.points.back().map(|p| p.at))
            .fold(0.0, f64::max);
        State {
            now,
            next_id: hosts.iter().map(|(i, _)| i + 1).max().unwrap_or(0),
            hosts,
            selected: 0,
            columns: o.columns.clone(),
            column_sets,
            column_set: 0,
            view: o.view,
            paused: false,
            input: None,
            problem: None,
            kind: o.kind,
            window: o.window,
            memory: o.memory,
            until: None,
            log: VecDeque::new(),
            log_shown: false,
            log_top: None,
            log_rows: Cell::new(20),
        }
    }

    /// Adds records to the log view, dropping those older than `memory`, as the graph does.
    pub fn remember(&mut self, records: impl IntoIterator<Item = Record>) {
        self.log.extend(records);
        let since = ((self.now - self.memory) * 1000.0).max(0.0) as u64;
        let mut dropped = 0;
        while self
            .log
            .front()
            .is_some_and(|r| r.at_ms().is_some_and(|t| t < since))
        {
            self.log.pop_front();
            dropped += 1;
        }
        // What's on screen stays put while older records go.
        self.log_top = self.log_top.map(|t| t.saturating_sub(dropped));
    }

    /// The span the graph and the figures cover, in seconds since the Unix epoch.
    pub fn span(&self) -> (f64, f64) {
        let to = self.until.unwrap_or(self.now);
        ((to - self.window).max(0.0), to.max(1.0))
    }

    /// The figures to show for a host and its hops: all of them when live, else only the
    /// rounds on the graph.
    fn figures(&self, h: &Host) -> (Stats, Vec<Stats>) {
        match self.until {
            None => (
                h.stats.clone(),
                h.hops.iter().map(|h| h.stats.clone()).collect(),
            ),
            Some(_) => {
                let (from, to) = self.span();
                h.between(from, to)
            }
        }
    }

    /// Moves the graph `by` seconds, no earlier than a full window after the oldest round,
    /// and back to following `now` once it reaches it.
    fn pan(&mut self, by: f64) {
        let oldest = self
            .hosts
            .iter()
            .filter_map(|(_, h)| h.points.front().map(|p| p.at))
            .fold(self.now, f64::min);
        let to = (self.until.unwrap_or(self.now) + by).max(oldest + self.window);
        self.until = (to < self.now).then_some(to);
    }

    /// Scrolls the log `by` records, holding it still until it reaches the newest.
    fn scroll(&mut self, by: isize) {
        let page = self.log_rows.get();
        let last = self.log.len().saturating_sub(page);
        let top = self
            .log_top
            .unwrap_or(last)
            .saturating_add_signed(by)
            .min(last);
        self.log_top = (top < last).then_some(top);
    }

    pub fn apply(&mut self, round: Round) {
        self.now = self.now.max(round.at);
        for (id, reply) in round.replies {
            if let Some((_, h)) = self.hosts.iter_mut().find(|(i, _)| *i == id) {
                h.record(round.at, self.memory, &reply);
            }
        }
        self.remember(round.records);
    }

    fn shows(&self, graph: bool) -> bool {
        match self.view {
            View::Both => true,
            View::Graph => graph,
            View::Hops => !graph,
        }
    }

    /// `g` and `h`: show or hide one pane, never both hidden.
    fn toggle(&mut self, graph: bool) {
        self.view = match (self.view, graph) {
            (View::Both, true) => View::Hops,
            (View::Both, false) => View::Graph,
            (View::Graph, true) | (View::Hops, false) => self.view,
            (View::Graph, false) | (View::Hops, true) => View::Both,
        };
    }
}

/// What a key asks for besides changing [`State`].
#[derive(Debug, PartialEq)]
pub enum Effect {
    None,
    Quit,
    Add(u64, String, Kind),
    Remove(u64),
    Pause(bool),
}

pub fn key(st: &mut State, code: KeyCode, mods: KeyModifiers) -> Effect {
    if code == KeyCode::Char('c') && mods.contains(KeyModifiers::CONTROL) {
        return Effect::Quit;
    }
    if let Some(buf) = &mut st.input {
        match code {
            KeyCode::Enter => {
                let name = buf.trim().to_string();
                if name.is_empty() {
                    st.input = None;
                    return Effect::None;
                }
                match Kind::of(&name, st.kind) {
                    Ok(kind) => {
                        st.input = None;
                        st.problem = None;
                        let id = st.next_id;
                        st.next_id += 1;
                        st.hosts.push((id, Host::new(&name, kind)));
                        st.selected = st.hosts.len() - 1;
                        return Effect::Add(id, name, kind);
                    }
                    // The typing stays, to fix.
                    Err(e) => st.problem = Some(e),
                }
            }
            KeyCode::Esc => {
                st.input = None;
                st.problem = None;
            }
            KeyCode::Backspace => {
                buf.pop();
            }
            KeyCode::Char(c) if !c.is_whitespace() => buf.push(c),
            _ => {}
        }
        return Effect::None;
    }
    let page = st.log_rows.get().max(1) as isize;
    match code {
        KeyCode::Char('l') => st.log_shown = !st.log_shown,
        KeyCode::Up if st.log_shown => st.scroll(-1),
        KeyCode::Down if st.log_shown => st.scroll(1),
        KeyCode::PageUp if st.log_shown => st.scroll(-page),
        KeyCode::PageDown if st.log_shown => st.scroll(page),
        KeyCode::Home if st.log_shown => st.log_top = Some(0),
        KeyCode::End if st.log_shown => st.log_top = None,
        KeyCode::Left | KeyCode::Right => {
            let step = if mods.contains(KeyModifiers::SHIFT) {
                st.window
            } else {
                st.window / 2.0
            };
            st.pan(if code == KeyCode::Left { -step } else { step });
        }
        KeyCode::End => st.until = None,
        KeyCode::Char('q') | KeyCode::Esc => return Effect::Quit,
        KeyCode::Char('a') => st.input = Some(String::new()),
        KeyCode::Char('d') if !st.hosts.is_empty() => {
            let (id, _) = st.hosts.remove(st.selected);
            st.selected = st.selected.min(st.hosts.len().saturating_sub(1));
            return Effect::Remove(id);
        }
        KeyCode::Up => st.selected = st.selected.saturating_sub(1),
        KeyCode::Down => st.selected = (st.selected + 1).min(st.hosts.len().saturating_sub(1)),
        KeyCode::Tab => {
            st.view = match st.view {
                View::Both => View::Graph,
                View::Graph => View::Hops,
                View::Hops => View::Both,
            }
        }
        KeyCode::Char('g') => st.toggle(true),
        KeyCode::Char('h') => st.toggle(false),
        KeyCode::Char('c') => {
            st.column_set = (st.column_set + 1) % st.column_sets.len();
            st.columns = st.column_sets[st.column_set].clone();
        }
        KeyCode::Char('p') => {
            st.paused = !st.paused;
            return Effect::Pause(st.paused);
        }
        _ => {}
    }
    Effect::None
}

/// Where the graph and the hops go: stacked when tall, side by side when wide, else only the
/// first shown.
pub fn panes(area: Rect, st: &State) -> (Option<Rect>, Option<Rect>) {
    match (st.shows(true), st.shows(false)) {
        (true, true) if area.height >= TALL => {
            let [g, h] =
                Layout::vertical([Constraint::Percentage(55), Constraint::Fill(1)]).areas(area);
            (Some(g), Some(h))
        }
        (true, true) if area.width >= WIDE => {
            let [g, h] =
                Layout::horizontal([Constraint::Percentage(50), Constraint::Fill(1)]).areas(area);
            (Some(g), Some(h))
        }
        (true, _) => (Some(area), None),
        (false, _) => (None, Some(area)),
    }
}

pub fn draw(f: &mut Frame, st: &State) {
    let [body, footer] =
        Layout::vertical([Constraint::Fill(1), Constraint::Length(1)]).areas(f.area());
    if st.log_shown {
        draw_log(f, body, st);
    } else {
        let (graph, hops) = panes(body, st);
        if let Some(a) = graph {
            draw_graph(f, a, st);
        }
        if let Some(a) = hops {
            draw_hops(f, a, st);
        }
    }
    let line = match &st.input {
        Some(buf) => Line::from(vec![
            Span::styled(" Add host: ", Style::new().add_modifier(Modifier::BOLD)),
            Span::raw(format!("{buf}█")),
            match &st.problem {
                Some(p) => Span::styled(format!("   {p}"), Style::new().fg(Color::Red)),
                None => Span::styled(
                    "   host, gateway, tcp://host:port, dns://host or https://url · Enter add · Esc cancel",
                    Style::new().fg(Color::DarkGray),
                ),
            },
        ]),
        None if st.log_shown => Line::from(vec![
            Span::styled(
                " ↑↓ PgUp PgDn Home scroll  End follow  l close  p pause  q quit",
                Style::new().fg(Color::DarkGray),
            ),
            Span::styled(
                if st.paused { "  PAUSED" } else { "" },
                Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD),
            ),
        ]),
        None => Line::from(vec![
            Span::styled(
                " a add  d remove  ↑↓ select  ←→ time  End live  Tab view  g graph  h hops  l log  c columns  p pause  q quit",
                Style::new().fg(Color::DarkGray),
            ),
            Span::styled(
                if st.paused { "  PAUSED" } else { "" },
                Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD),
            ),
        ]),
    };
    f.render_widget(Paragraph::new(line), footer);
}

fn draw_graph(f: &mut Frame, area: Rect, st: &State) {
    let (from, to) = st.span();
    let shown = |t: f64| t >= from && t <= to;
    let replies: Vec<Vec<(f64, f64)>> = st
        .hosts
        .iter()
        .map(|(_, h)| {
            h.points
                .iter()
                .filter(|p| shown(p.at))
                .filter_map(|p| p.rtt_ms.map(|v| (p.at, f64::from(v))))
                .collect()
        })
        .collect();
    let top = replies
        .iter()
        .flatten()
        .map(|(_, v)| *v)
        .fold(1.0_f64, f64::max)
        * 1.15;
    let lost: Vec<(f64, f64)> = st
        .hosts
        .iter()
        .flat_map(|(_, h)| {
            h.points
                .iter()
                .filter(|p| shown(p.at) && p.rtt_ms.is_none())
                .map(|p| (p.at, top * 0.98))
        })
        .collect();
    let mut sets: Vec<Dataset> = st
        .hosts
        .iter()
        .zip(&replies)
        .enumerate()
        .map(|(i, ((_, h), data))| {
            let (s, _) = st.figures(h);
            let avg = s.avg().map_or("–".into(), |v| format!("{v:.1} ms"));
            Dataset::default()
                .name(format!("{} {avg} {:.0}% lost", h.name, s.loss() * 100.0))
                .marker(Marker::Braille)
                .graph_type(GraphType::Line)
                .style(Style::new().fg(COLORS[i % COLORS.len()]))
                .data(data)
        })
        .collect();
    if !lost.is_empty() {
        sets.push(
            Dataset::default()
                .name("lost")
                .marker(Marker::Dot)
                .graph_type(GraphType::Scatter)
                .style(Style::new().fg(Color::Red))
                .data(&lost),
        );
    }
    let ms = |v: f64| format!("{v:.0} ms");
    let title = match st.until {
        None => " Round trip ".to_string(),
        Some(_) => format!(" Round trip · {} ago · End for live ", ago(st.now - to)),
    };
    let right = match st.until {
        None => "now".to_string(),
        Some(_) => format!("-{}", ago(st.now - to)),
    };
    let chart = Chart::new(sets)
        .block(Block::bordered().title(title))
        .legend_position(Some(LegendPosition::TopLeft))
        .hidden_legend_constraints((Constraint::Percentage(90), Constraint::Percentage(90)))
        .x_axis(
            Axis::default()
                .bounds([from, to])
                .labels([format!("-{}", ago(st.now - from)), right])
                .style(Style::new().fg(Color::DarkGray)),
        )
        .y_axis(
            Axis::default()
                .bounds([0.0, top])
                .labels([ms(0.0), ms(top / 2.0), ms(top)])
                .style(Style::new().fg(Color::DarkGray)),
        );
    f.render_widget(chart, area);
}

fn draw_hops(f: &mut Frame, area: Rect, st: &State) {
    let mut rows = Vec::new();
    let mut selected_row = None;
    for (i, (_, h)) in st.hosts.iter().enumerate() {
        if i == st.selected {
            selected_row = Some(rows.len());
        }
        let label = match &h.error {
            Some(e) => format!("● {} {}: {e}", h.label(), h.kind),
            None => format!("● {} {}", h.label(), h.kind),
        };
        let (stats, hop_stats) = st.figures(h);
        let mut cells = vec![label];
        cells.extend(st.columns.iter().map(|c| c.cell(&stats)));
        rows.push(
            Row::new(cells).style(
                Style::new()
                    .fg(COLORS[i % COLORS.len()])
                    .add_modifier(Modifier::BOLD),
            ),
        );
        for (n, (hop, stats)) in h.hops.iter().zip(&hop_stats).enumerate() {
            let mut cells = vec![format!(
                "  {:>2}. {}",
                n + 1,
                hop.addr.map_or("???".into(), named)
            )];
            cells.extend(st.columns.iter().map(|c| c.cell(stats)));
            rows.push(Row::new(cells));
        }
    }
    let mut header = vec!["Host".to_string()];
    header.extend(st.columns.iter().map(|c| c.title().to_string()));
    let mut widths = vec![Constraint::Fill(1)];
    widths.extend(st.columns.iter().map(|_| Constraint::Length(7)));
    let table = Table::new(rows, widths)
        .header(Row::new(header).style(Style::new().add_modifier(Modifier::UNDERLINED)))
        .block(Block::bordered().title(match st.until {
            None => " Hops ".to_string(),
            Some(_) => format!(" Hops · the graph's {} ", ago(st.window)),
        }))
        .row_highlight_style(Style::new().add_modifier(Modifier::REVERSED));
    let mut state = ratatui::widgets::TableState::default().with_selected(selected_row);
    f.render_stateful_widget(table, area, &mut state);
}

/// `90` → `1m30s`: how far back, as the graph's axis says it.
fn ago(secs: f64) -> String {
    let s = secs.max(0.0).round() as u64;
    match (s / 3600, s / 60 % 60, s % 60) {
        (0, 0, s) => format!("{s}s"),
        (0, m, 0) => format!("{m}m"),
        (0, m, s) => format!("{m}m{s:02}s"),
        (h, 0, _) => format!("{h}h"),
        (h, m, _) => format!("{h}h{m:02}m"),
    }
}

/// One record as a row: when, what, where, and what came back.
fn log_row(r: &Record) -> Row<'_> {
    let text = |v: Option<&String>| v.cloned().unwrap_or_default();
    let what = match (r.ty.as_str(), &r.kind) {
        ("reply", Some(k)) => k.clone(),
        (ty, _) => ty.to_string(),
    };
    let status = match &r.status {
        Some(serde_json::Value::String(s)) => s.clone(),
        Some(v) => v.to_string(),
        None => String::new(),
    };
    let detail: Vec<String> = [
        Some(status),
        r.rcode.clone(),
        r.http_version.clone(),
        r.reason.clone(),
    ]
    .into_iter()
    .flatten()
    .filter(|s| !s.is_empty())
    .collect();
    let answered = r.result.as_deref() == Some("answered");
    Row::new(vec![
        r.at.get(11..23).unwrap_or(&r.at).to_string(),
        what,
        r.target.clone(),
        text(r.target_ip.as_ref()),
        r.ttl.map_or(String::new(), |t| t.to_string()),
        text(r.result.as_ref()),
        r.rtt_ms.map_or(String::new(), |v| format!("{v:.1}")),
        text(r.responder_rdns.as_ref().or(r.responder_ip.as_ref())),
        detail.join(" "),
    ])
    .style(if answered {
        Style::new()
    } else {
        Style::new().fg(Color::LightRed)
    })
}

fn draw_log(f: &mut Frame, area: Rect, st: &State) {
    // Borders and the header row.
    let rows = usize::from(area.height.saturating_sub(3)).max(1);
    st.log_rows.set(rows);
    let last = st.log.len().saturating_sub(rows);
    let top = st.log_top.unwrap_or(last).min(last);
    let shown: Vec<Row> = st.log.iter().skip(top).take(rows).map(log_row).collect();
    let title = match st.log_top {
        None => format!(" Log · {} records · following ", st.log.len()),
        Some(_) => format!(
            " Log · {}–{} of {} · End to follow ",
            top + 1,
            (top + rows).min(st.log.len()),
            st.log.len()
        ),
    };
    let header = [
        "Time (UTC)",
        "Kind",
        "Target",
        "IP",
        "TTL",
        "Result",
        "RTT",
        "Responder",
        "Status",
    ];
    let widths = [
        Constraint::Length(12),
        Constraint::Length(10),
        Constraint::Fill(2),
        Constraint::Length(15),
        Constraint::Length(3),
        Constraint::Length(9),
        Constraint::Length(7),
        Constraint::Fill(2),
        Constraint::Fill(1),
    ];
    let table = Table::new(shown, widths)
        .header(Row::new(header).style(Style::new().add_modifier(Modifier::UNDERLINED)))
        .block(Block::bordered().title(title));
    f.render_widget(table, area);
}

pub fn run(
    o: &Options,
    hosts: Vec<(u64, Host)>,
    log: Vec<Record>,
    targets: Targets,
    rounds: mpsc::Receiver<Round>,
    paused: Arc<AtomicBool>,
) -> Result<(), String> {
    let mut st = State::new(o, hosts);
    st.remember(log);
    if st.hosts.is_empty() {
        st.input = Some(String::new());
    }
    let mut terminal = ratatui::try_init().map_err(|e| e.to_string())?;
    let mut n = 0u64;
    let r = (|| -> std::io::Result<()> {
        loop {
            while let Ok(round) = rounds.try_recv() {
                st.apply(round);
                n += 1;
                if o.count.is_some_and(|c| n >= c) {
                    return Ok(());
                }
            }
            terminal.draw(|f| draw(f, &st))?;
            if !event::poll(Duration::from_millis(100))? {
                continue;
            }
            let Event::Key(k) = event::read()? else {
                continue;
            };
            // Windows reports releases too.
            if k.kind != KeyEventKind::Press {
                continue;
            }
            match key(&mut st, k.code, k.modifiers) {
                Effect::Quit => return Ok(()),
                Effect::Add(id, name, kind) => targets.lock().unwrap().push((id, name, kind)),
                Effect::Remove(id) => targets.lock().unwrap().retain(|(i, _, _)| *i != id),
                Effect::Pause(p) => paused.store(p, Ordering::SeqCst),
                Effect::None => {}
            }
        }
    })();
    ratatui::restore();
    r.map_err(|e| e.to_string())?;
    // What was on screen stays readable after the alternate screen goes.
    let hosts: Vec<Host> = st.hosts.into_iter().map(|(_, h)| h).collect();
    print!(
        "{}",
        super::report(&hosts, &st.columns, st.view != View::Graph)
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ping::stats::{HopAnswer, Kind, Reply};
    use ratatui::{Terminal, backend::TestBackend};

    fn state() -> State {
        let o = super::super::parse(&[]).unwrap();
        let mut st = State::new(
            &o,
            vec![
                (0, Host::new("1.1.1.1", Kind::Icmp)),
                (1, Host::new("9.9.9.9", Kind::Icmp)),
            ],
        );
        for t in 0..10 {
            st.apply(Round {
                at: t as f64,
                replies: vec![(
                    0,
                    Reply {
                        addr: Some("1.1.1.1".parse().unwrap()),
                        rtt_ms: (t != 4).then_some(10.0 + t as f32),
                        path: Some(vec![
                            Some(HopAnswer::new(
                                "192.168.1.1".parse().unwrap(),
                                Some(1.0),
                                false,
                            )),
                            Some(HopAnswer::new("1.1.1.1".parse().unwrap(), Some(10.0), true)),
                        ]),
                        ..Default::default()
                    },
                )],
                records: Vec::new(),
            });
        }
        st
    }

    fn screen(st: &State, w: u16, h: u16) -> String {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| draw(f, st)).unwrap();
        let buf = t.backend().buffer().clone();
        (0..h)
            .map(|y| {
                (0..w)
                    .map(|x| buf[(x, y)].symbol().to_string())
                    .collect::<String>()
                    + "\n"
            })
            .collect()
    }

    #[test]
    fn panes_stack_when_tall_sit_side_by_side_when_wide_else_one() {
        let st = state();
        let (g, h) = panes(Rect::new(0, 0, 100, 40), &st);
        assert!(g.unwrap().y < h.unwrap().y);
        let (g, h) = panes(Rect::new(0, 0, 160, 20), &st);
        assert!(g.unwrap().x < h.unwrap().x);
        let (g, h) = panes(Rect::new(0, 0, 80, 20), &st);
        assert!(g.is_some() && h.is_none());
    }

    #[test]
    fn draws_the_graph_and_the_hops() {
        let s = screen(&state(), 110, 40);
        assert!(s.contains("Round trip"), "{s}");
        assert!(s.contains("1.1.1.1 14.6 ms 10% lost"), "{s}");
        assert!(s.contains("Loss%"), "{s}");
        assert!(s.contains("1. 192.168.1.1"), "{s}");
        assert!(s.contains("a add"), "{s}");
    }

    fn record(at_ms: u64, result: &str) -> Record {
        Record {
            ty: "reply".into(),
            at: crate::ping::log::utc_ms(at_ms),
            target: "icmp://1.1.1.1".into(),
            kind: Some("icmp".into()),
            target_ip: Some("1.1.1.1".into()),
            result: Some(result.into()),
            rtt_ms: Some(12.5),
            ..Default::default()
        }
    }

    #[test]
    fn arrows_scroll_the_graph_back_and_its_figures_follow() {
        let mut st = state();
        st.window = 4.0;
        let none = KeyModifiers::NONE;
        key(&mut st, KeyCode::Left, none);
        assert_eq!(st.until, Some(7.0), "half a window back");
        key(&mut st, KeyCode::Left, KeyModifiers::SHIFT);
        assert_eq!(
            st.until,
            Some(4.0),
            "no earlier than a window past the oldest round"
        );
        let (s, hops) = st.figures(&st.hosts[0].1);
        assert_eq!((s.sent, s.lost), (5, 1), "rounds 0 to 4");
        assert_eq!(hops[0].sent, 5);
        let screen = screen(&st, 110, 40);
        assert!(screen.contains("5s ago"), "{screen}");
        key(&mut st, KeyCode::Right, KeyModifiers::SHIFT);
        key(&mut st, KeyCode::Right, KeyModifiers::SHIFT);
        assert_eq!(st.until, None, "back to live");
        key(&mut st, KeyCode::Left, none);
        key(&mut st, KeyCode::End, none);
        assert_eq!(st.until, None);
        assert_eq!(st.figures(&st.hosts[0].1).0, st.hosts[0].1.stats);
    }

    #[test]
    fn the_log_view_follows_until_scrolled() {
        let mut st = state();
        st.remember((0..100).map(|i| record(i * 100, if i == 99 { "lost" } else { "answered" })));
        let none = KeyModifiers::NONE;
        key(&mut st, KeyCode::Char('l'), none);
        let s = screen(&st, 140, 20);
        assert!(s.contains("100 records · following"), "{s}");
        assert!(s.contains("icmp://1.1.1.1"), "{s}");
        assert!(s.contains("lost"), "the newest is on screen: {s}");
        key(&mut st, KeyCode::PageUp, none);
        assert!(st.log_top.is_some());
        let before = st.log_top;
        st.remember([record(10_000, "answered")]);
        assert_eq!(st.log_top, before, "new records don't move a scrolled view");
        key(&mut st, KeyCode::Home, none);
        let s = screen(&st, 140, 20);
        assert!(s.contains("1–"), "{s}");
        key(&mut st, KeyCode::End, none);
        assert_eq!(st.log_top, None);
        key(&mut st, KeyCode::Down, none);
        assert_eq!(
            st.log_top, None,
            "scrolling past the newest keeps following"
        );
        key(&mut st, KeyCode::Char('l'), none);
        assert!(screen(&st, 110, 40).contains("Round trip"));
    }

    #[test]
    fn the_log_keeps_what_memory_keeps() {
        let mut st = state();
        st.memory = 5.0;
        st.remember((0..30_000).map(|i| record(4_000 + i / 30, "answered")));
        assert_eq!(st.log.len(), 30_000, "no limit but memory");
        st.now = 1_000.0;
        st.remember([record(1_000_000, "answered")]);
        assert_eq!(st.log.len(), 1, "older than memory goes");
    }

    #[test]
    fn ago_reads_like_the_axis() {
        assert_eq!(ago(42.0), "42s");
        assert_eq!(ago(120.0), "2m");
        assert_eq!(ago(90.0), "1m30s");
        assert_eq!(ago(7200.0), "2h");
        assert_eq!(ago(3900.0), "1h05m");
    }

    #[test]
    fn keys_add_remove_and_switch() {
        let mut st = state();
        let none = KeyModifiers::NONE;
        assert_eq!(key(&mut st, KeyCode::Char('a'), none), Effect::None);
        for c in "example.com".chars() {
            key(&mut st, KeyCode::Char(c), none);
        }
        assert_eq!(
            key(&mut st, KeyCode::Enter, none),
            Effect::Add(2, "example.com".into(), Kind::Icmp)
        );
        assert_eq!(st.hosts.len(), 3);
        assert_eq!(st.selected, 2);
        assert_eq!(key(&mut st, KeyCode::Char('d'), none), Effect::Remove(2));
        assert_eq!(st.hosts.len(), 2);
        key(&mut st, KeyCode::Char('g'), none);
        assert_eq!(st.view, View::Hops);
        key(&mut st, KeyCode::Char('h'), none);
        assert_eq!(st.view, View::Hops, "the last pane stays");
        key(&mut st, KeyCode::Tab, none);
        assert_eq!(st.view, View::Both);
        let before = st.columns.clone();
        key(&mut st, KeyCode::Char('c'), none);
        assert_ne!(st.columns, before);
        assert_eq!(key(&mut st, KeyCode::Char('p'), none), Effect::Pause(true));
        assert_eq!(
            key(&mut st, KeyCode::Char('c'), KeyModifiers::CONTROL),
            Effect::Quit
        );
    }
}
