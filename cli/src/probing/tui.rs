//! The full-screen `probe`: the graph above the hops when the console is tall enough, beside
//! them when it is wide enough, else one at a time with Tab.

use super::{
    Options, Round, Targets, View,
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
    pub window: f64,
    /// Seconds of results each host keeps.
    memory: f64,
    /// When the newest round was sent, in seconds since the Unix epoch.
    pub now: f64,
    /// Where the graph ends when scrolled back in time; `None` follows `now`.
    pub until: Option<f64>,
    next_id: u64,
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
            window: o.window,
            memory: o.memory,
            until: None,
        }
    }

    /// The span the graph and the figures cover, in seconds since the Unix epoch.
    fn span(&self) -> (f64, f64) {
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

    pub fn apply(&mut self, round: Round) {
        self.now = self.now.max(round.at);
        for (id, reply) in round.replies {
            if let Some((_, h)) = self.hosts.iter_mut().find(|(i, _)| *i == id) {
                h.record(round.at, self.memory, &reply);
            }
        }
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
                match super::url(&name) {
                    Ok((name, kind)) => {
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
    match code {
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
    let (graph, hops) = panes(body, st);
    if let Some(a) = graph {
        draw_graph(f, a, st);
    }
    if let Some(a) = hops {
        draw_hops(f, a, st);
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
        None => Line::from(vec![
            Span::styled(
                " a add  d remove  ↑↓ select  ←→ time  End live  Tab view  g graph  h hops  c columns  p pause  q quit",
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
        // The hops are by TTL from 1 (spec `rules/hop-trace.md`, Silent hops).
        let silent: Vec<(u8, bool)> = (1..)
            .zip(&h.hops)
            .map(|(ttl, hop)| (ttl, hop.addr.is_none()))
            .collect();
        for line in model::fold_silent_hops(&silent) {
            let n = match line {
                model::HopLine::Hop(n) => n,
                model::HopLine::Silent { from, to } => {
                    rows.push(
                        Row::new(vec![format!("  {from:>2}–{to}. no reply")])
                            .style(Style::new().add_modifier(Modifier::DIM)),
                    );
                    continue;
                }
            };
            let Some(stats) = hop_stats.get(n) else {
                continue;
            };
            let hop = &h.hops[n];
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

pub fn run(
    o: &Options,
    hosts: Vec<(u64, Host)>,
    targets: Targets,
    rounds: mpsc::Receiver<Round>,
    paused: Arc<AtomicBool>,
) -> Result<(), String> {
    let mut st = State::new(o, hosts);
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
    use crate::probing::stats::{HopAnswer, Kind, Reply};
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

    #[test]
    fn silent_hops_in_a_row_draw_as_one_line() {
        // A documentation address (RFC 5737) has no reverse DNS name, so the label is the
        // address whatever the shared name cache has learned from other tests.
        let o = super::super::parse(&[]).unwrap();
        let mut st = State::new(&o, vec![(0, Host::new("203.0.113.1", Kind::Icmp))]);
        let hop = |a: &str, reached| Some(HopAnswer::new(a.parse().unwrap(), Some(1.0), reached));
        st.apply(Round {
            at: 0.0,
            replies: vec![(
                0,
                Reply {
                    addr: Some("203.0.113.1".parse().unwrap()),
                    rtt_ms: Some(10.0),
                    path: Some(vec![
                        hop("192.168.1.1", false),
                        None,
                        None,
                        hop("203.0.113.1", true),
                    ]),
                    ..Default::default()
                },
            )],
            records: Vec::new(),
        });
        let s = screen(&st, 110, 40);
        assert!(s.contains("2–3. no reply"), "{s}");
        assert!(s.contains("4. 203.0.113.1"), "{s}");
        assert!(!s.contains("???"), "{s}");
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
            Effect::Add(2, "icmp://example.com".into(), Kind::Icmp)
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
