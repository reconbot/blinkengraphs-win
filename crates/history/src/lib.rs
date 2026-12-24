pub mod archive;
pub mod pause;
pub mod range;
mod sketch;
mod store;
pub use archive::Row;
pub use range::{GraphPoint, Range, State};
pub use sketch::{Sketch, index as sketch_index, rep as sketch_rep};

use archive::{Archive, written};
use model::{Aggregate, HopResult, LinkId, Metric, Probe, ProbeResult, ProbeStat, Sample};
use pause::{Pause, Resume, paused_s};
use range::Sources;
use rusqlite::Connection;
use std::cell::RefCell;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
    net::IpAddr,
    path::Path,
};
use store::Store;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Metric(Metric),
    /// A Probe on one Link; `None` where Links aren't known (tests, fixtures).
    Probe(Option<LinkId>, Probe),
    /// A Metric of one Link's adapter: its throughput.
    LinkMetric(LinkId, Metric),
}

impl Key {
    /// Stable across restarts: `<url>#<series>` (spec `rules/history.md`), then the Link,
    /// named by its NET_LUID and Gateway. A network Probe's one key is its `latency`, whose
    /// Rows count its losses too.
    fn id(&self) -> String {
        let metric = |m: Metric| format!("{}#{}", m.url(), m.series());
        match self {
            Key::Metric(m) => metric(*m),
            Key::Probe(None, p) => format!("{p}#latency"),
            Key::Probe(Some(l), p) => format!("{p}#latency on {l}"),
            Key::LinkMetric(l, m) => format!("{} on {l}", metric(*m)),
        }
    }

    fn from_id(id: &str) -> Option<Key> {
        let (series, link) = match id.split_once(" on ") {
            Some((s, l)) => (s, Some(l.parse::<LinkId>().ok()?)),
            None => (id, None),
        };
        let (url, name) = series.rsplit_once('#')?;
        if name == "latency" {
            return Some(Key::Probe(link, url.parse().ok()?));
        }
        let metric = Metric::ALL
            .into_iter()
            .find(|m| m.url() == url && m.series() == name)?;
        Some(match link {
            Some(l) => Key::LinkMetric(l, metric),
            None => Key::Metric(metric),
        })
    }
}

/// One row of an mtr-style table.
#[derive(Clone, Debug, PartialEq)]
pub struct Hop {
    pub ttl: u8,
    pub addr: Option<IpAddr>,
    pub sent: u32,
    pub loss: f32,
    pub last_ms: Option<f32>,
    pub best_ms: Option<f32>,
    pub avg_ms: Option<f32>,
    pub worst_ms: Option<f32>,
    /// The latency graph: one entry per sweep, oldest first, `None` where this Hop timed out or
    /// wasn't sent to, so every Hop's entries line up (spec `rules/hop-trace.md`, Latency graph).
    pub rtts: Vec<Option<f32>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Summary {
    /// Absent when nothing replied.
    pub value: Option<f32>,
    pub loss: f32,
}

/// How much History keeps and what "now" means. Callers fill it from the merged defaults
/// (spec `defaults.json` `history` and `hop_trace`), plus the user's retention choice.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    /// How far back Raw keeps results.
    pub raw_s: u64,
    /// A1, A2 and A3: `(step_s, rows kept)`. A3's Rows kept are the user's days.
    pub archives: [(u64, u64); 3],
    /// Replies kept per Hop.
    pub hop_window: usize,
    /// The window "now" means for loss, RTT and the Verdict.
    pub recent_window_s: u64,
    /// How long after its `at` a result can still arrive (`archive::grace_s`).
    pub grace_s: u64,
    /// How long after measuring resumes a Pause still lasts, while the network comes back
    /// (spec `rules/history.md`, Pauses; ADR 0019).
    pub settle_s: f64,
    /// How long nothing is measured after a wake or a launch at sign-in.
    pub wake_delay_s: f64,
}

#[derive(Default)]
struct HopTrack {
    addr: Option<IpAddr>,
    /// `(at, rtt)`. One sweep's results share their `at`.
    rtts: VecDeque<(u64, Option<f32>)>,
    reached: bool,
}

/// Rows of one key and Archive read from the store, kept while no step is written.
struct Cached {
    generation: u64,
    from: u64,
    archive: Archive,
}

/// Raw reaches disk this often, inside the spec's 10 s bound (spec `rules/history.md`, Raw).
const RAW_WRITE_S: u64 = 5;

pub struct History {
    limits: Limits,
    raw: HashMap<Key, VecDeque<(u64, Option<f32>)>>,
    pauses: Vec<Pause>,
    hops: HashMap<(Option<LinkId>, Probe), Vec<HopTrack>>,
    /// When each Probe the OS last refused to send was refused, until it is sent again. Kept
    /// in memory only: `denied` records nothing (spec `rules/probe-stats.md`).
    denied: HashMap<(Option<LinkId>, Probe), u64>,
    /// Each Probe's interval in seconds, which widens its stats window (spec
    /// `rules/probe-stats.md`, Stats). A Probe not listed runs every second.
    intervals: HashMap<Probe, f64>,
    /// The Followed Adapter's Link, which the Verdict and Meters speak for.
    followed: Option<LinkId>,
    /// The Links that are up, by adapter alias: where a Probe with `via` runs.
    adapters: HashMap<String, LinkId>,
    /// When the followed Link changed, for markers on Raw ranges.
    link_changes: VecDeque<(u64, Option<LinkId>)>,
    last_sample: Option<Sample>,
    store: Store,
    unwritten: Vec<(String, u64, Option<f32>)>,
    unwritten_pauses: Vec<Pause>,
    unwritten_hops: Vec<(String, HopResult)>,
    unwritten_links: Vec<(u64, Option<LinkId>)>,
    unwritten_episodes: Vec<(String, u64, u64, String)>,
    raw_written_at: u64,
    /// The newest `now` seen.
    clock: u64,
    /// Per Archive, the first step not yet written; `None` until the first result.
    cursors: [Option<u64>; 3],
    /// Bumped whenever a step is written, so cached Rows are reread.
    generation: u64,
    cache: RefCell<HashMap<(usize, Key), Cached>>,
    storage: Option<Storage>,
}

/// What the history database holds now.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Storage {
    pub bytes: u64,
    pub rows: u64,
}

/// Bytes per stored Row when the database is too young to measure (research 06, synthetic data).
const BYTES_PER_ROW: f64 = 94.0;

/// Disk needed to keep `days` of All for `series` keys, from the measured Row size once there is
/// enough data. Each key holds A1 and A2 in full and one A3 Row a day.
pub fn estimate_bytes(series: usize, limits: &Limits, days: u32, measured: Option<Storage>) -> u64 {
    let per_row = measured
        .filter(|s| s.rows >= 1000)
        .map_or(BYTES_PER_ROW, |s| s.bytes as f64 / s.rows as f64);
    let rows = limits.archives[0].1 + limits.archives[1].1 + days as u64;
    (series as f64 * rows as f64 * per_row) as u64
}

impl History {
    /// `db: None` keeps everything in memory (tests, or a disk that refuses writes).
    pub fn open(db: Option<&Path>, limits: Limits) -> Self {
        Self::open_at(db, limits, model::now_f64(), false)
    }

    /// Opens History at `launch`. The time since measuring last stopped is a Pause: the one a
    /// shutdown or suspend began, or after a kill, one from the second after the newest result
    /// on disk. It ends the settle time after `launch`, or the Wake Delay after it at sign-in.
    pub fn open_at(db: Option<&Path>, limits: Limits, launch: f64, at_sign_in: bool) -> Self {
        let store = Store::open(db);
        let now = launch as u64;
        let cursors = [0, 1, 2].map(|i| store.cursor(i));
        // Raw for steps not yet written is reloaded too, so a restart writes them.
        let since = now.saturating_sub(limits.raw_s);
        let since = cursors[0].map_or(since, |c| since.min(c.saturating_sub(1)));
        let mut h = Self {
            limits,
            raw: HashMap::new(),
            pauses: store.load_pauses(since as f64),
            hops: HashMap::new(),
            denied: HashMap::new(),
            intervals: HashMap::new(),
            followed: None,
            adapters: HashMap::new(),
            link_changes: VecDeque::new(),
            last_sample: None,
            unwritten: Vec::new(),
            unwritten_pauses: Vec::new(),
            unwritten_hops: Vec::new(),
            unwritten_links: Vec::new(),
            unwritten_episodes: Vec::new(),
            raw_written_at: 0,
            clock: 0,
            cursors,
            generation: 0,
            cache: RefCell::new(HashMap::new()),
            storage: None,
            store,
        };
        let mut newest = None;
        for (id, at, v) in h.store.load_raw(since) {
            if let Some(key) = Key::from_id(&id) {
                newest = newest.max(Some(at));
                h.push(key, at, v);
            }
        }
        // Hop rows and Link changes live in Raw too, so a restart keeps them.
        for (series, mut hop) in h.store.load_hops(since) {
            if let Some(Key::Probe(link, trace)) = Key::from_id(&series) {
                hop.trace = trace;
                h.track_hop(link, &hop);
            }
        }
        h.link_changes = h.store.load_link_changes().into();
        let pause_s =
            Resume::Launch { at_sign_in }.pause_s(h.limits.settle_s, h.limits.wake_delay_s);
        let end = launch + pause_s;
        if let Some(open) = h.pauses.iter_mut().find(|p| p.end.is_infinite()) {
            open.end = end;
            h.unwritten_pauses.push(*open);
        } else {
            let newest = newest.max(h.store.alive());
            let p = Pause::at_launch(newest, launch, pause_s);
            if p.begin < p.end {
                h.pauses.push(p);
                h.unwritten_pauses.push(p);
            }
        }
        h.storage = h.measure();
        h
    }

    /// Measuring goes on at `now`, though nothing may be recorded, as while Offline: Raw gets
    /// a mark on its next write, so a kill's Pause doesn't swallow this stretch.
    pub fn alive(&mut self, now: u64) {
        self.maintain(now);
    }

    /// Measuring stops at `at`; Raw reaches disk now, so a kill during the Pause loses nothing.
    pub fn begin_pause(&mut self, at: f64) {
        if self.pauses.iter().any(|p| p.end.is_infinite()) {
            return;
        }
        let p = Pause {
            begin: at,
            end: f64::INFINITY,
        };
        self.pauses.push(p);
        self.unwritten_pauses.push(p);
        self.write_raw();
    }

    /// The open Pause ends at `end`: the settle time after measuring resumed.
    pub fn end_pause(&mut self, end: f64) {
        if let Some(p) = self.pauses.iter_mut().find(|p| p.end.is_infinite()) {
            p.end = end.max(p.begin);
            self.unwritten_pauses.push(*p);
        }
    }

    /// Whether a Round from `start` to the end of its last Probe falls in a Pause, so it
    /// records nothing.
    pub fn cut(&self, start: f64, end: f64) -> bool {
        pause::cut(start, end, &self.pauses)
    }

    /// When the last Pause ends: infinite while measuring is stopped, `None` with no Pause kept.
    pub fn pause_end(&self) -> Option<f64> {
        self.pauses.iter().map(|p| p.end).reduce(f64::max)
    }

    /// The Pauses Raw still spans, oldest first.
    pub fn pauses(&self) -> Vec<Pause> {
        let mut p = self.pauses.clone();
        p.sort_by(|a, b| a.begin.total_cmp(&b.begin));
        p
    }

    pub fn record_sample(&mut self, s: &Sample) {
        self.maintain(s.at);
        for m in Metric::ALL {
            self.record(Key::Metric(m), s.at, Some(s.get(m) as f32));
        }
        self.last_sample = Some(s.clone());
    }

    pub fn record_probe(&mut self, r: &ProbeResult) {
        self.maintain(r.at);
        self.record(
            Key::Probe(self.followed.clone(), r.probe.clone()),
            r.at,
            r.rtt_ms,
        );
    }

    /// One Round's results, measured on `link`.
    pub fn record_round(
        &mut self,
        link: Option<&LinkId>,
        probes: &[ProbeResult],
        hops: &[HopResult],
    ) {
        for r in probes {
            self.maintain(r.at);
            self.record(Key::Probe(link.cloned(), r.probe.clone()), r.at, r.rtt_ms);
        }
        for h in hops {
            self.hop_on(link.cloned(), h);
        }
    }

    /// Each Probe's interval in seconds, as the engine runs them.
    pub fn set_intervals(&mut self, intervals: HashMap<Probe, f64>) {
        self.intervals = intervals;
    }

    /// `probe`'s stats window: `max(recent_window_s, 3 × interval)`.
    pub fn window_of(&self, probe: &Probe) -> u64 {
        let interval = self
            .intervals
            .get(probe)
            .or_else(|| self.intervals.get(&probe.with_via(None)))
            .copied()
            .unwrap_or(1.0);
        window_s(self.limits.recent_window_s, interval)
    }

    /// The OS refused to send `probe` on `link` at `at`: neither a reply nor a loss.
    pub fn record_denied(&mut self, link: Option<&LinkId>, probe: &Probe, at: u64) {
        self.denied.insert((link.cloned(), probe.clone()), at);
    }

    /// Whether the OS refused `probe` on `link` within the recent window, and it has not been
    /// sent since.
    pub fn denied_on(&self, link: Option<&LinkId>, probe: &Probe, now: u64) -> bool {
        self.denied
            .get(&(link.cloned(), probe.clone()))
            .is_some_and(|&at| now.saturating_sub(at) <= self.limits.recent_window_s)
    }

    /// One Link adapter's throughput at `at`, kept apart from the Followed Adapter's Metrics.
    pub fn record_link_rate(&mut self, link: &LinkId, at: u64, down: f64, up: f64) {
        self.maintain(at);
        self.record(
            Key::LinkMetric(link.clone(), Metric::NetDown),
            at,
            Some(down as f32),
        );
        self.record(
            Key::LinkMetric(link.clone(), Metric::NetUp),
            at,
            Some(up as f32),
        );
    }

    /// Which Link the Verdict, the Meters and `now` speak for, from `at` on.
    pub fn set_followed(&mut self, link: Option<LinkId>, at: u64) {
        if self.link_changes.back().map(|c| &c.1) != Some(&link) {
            self.link_changes.push_back((at, link.clone()));
            if self.store.persistent() {
                self.unwritten_links.push((at, link.clone()));
            }
        }
        self.followed = link;
    }

    pub fn followed(&self) -> Option<&LinkId> {
        self.followed.as_ref()
    }

    /// The Links that are up, by adapter alias.
    pub fn set_adapters(&mut self, adapters: HashMap<String, LinkId>) {
        self.adapters = adapters;
    }

    /// Whether the adapter `probe` is set to isn't up, so it sends nothing (spec
    /// `rules/probe.md`, `via`).
    pub fn adapter_missing(&self, probe: &Probe) -> bool {
        probe
            .via
            .as_ref()
            .is_some_and(|a| !self.adapters.contains_key(a))
    }

    /// The Link `probe` runs on: its `via` adapter's, else the followed one. `None` too while
    /// its adapter isn't up, where no result of a Probe with `via` is ever filed.
    pub fn link_of(&self, probe: &Probe) -> Option<&LinkId> {
        match &probe.via {
            Some(alias) => self.adapters.get(alias),
            None => self.followed.as_ref(),
        }
    }

    /// When the followed Link changed, oldest first, within Raw.
    pub fn link_changes(&self) -> Vec<(u64, Option<LinkId>)> {
        self.link_changes.iter().cloned().collect()
    }

    pub fn record_hop(&mut self, h: &HopResult) {
        self.hop_on(self.followed.clone(), h);
    }

    fn hop_on(&mut self, link: Option<LinkId>, h: &HopResult) {
        if self.store.persistent() {
            let series = Key::Probe(link.clone(), h.trace.clone()).id();
            self.unwritten_hops.push((series, h.clone()));
        }
        self.track_hop(link, h);
    }

    fn track_hop(&mut self, link: Option<LinkId>, h: &HopResult) {
        let track = self.hops.entry((link, h.trace.clone())).or_default();
        let i = h.ttl.saturating_sub(1) as usize;
        if track.len() <= i {
            track.resize_with(i + 1, HopTrack::default);
        }
        let t = &mut track[i];
        if h.addr.is_some() {
            t.addr = h.addr;
        }
        t.reached = h.reached;
        t.rtts.push_back((h.at, h.rtt_ms));
        if t.rtts.len() > self.limits.hop_window {
            t.rtts.pop_front();
        }
        if h.reached {
            track.truncate(i + 1);
        }
    }

    /// The Probes measured on the followed Link.
    pub fn probes(&self) -> Vec<Probe> {
        self.series_keys()
            .into_iter()
            .filter(|(l, _)| *l == self.followed)
            .map(|(_, p)| p)
            .collect()
    }

    /// Every Probe on every Link that has results in Raw, or that the OS refused to send.
    pub fn series_keys(&self) -> Vec<(Option<LinkId>, Probe)> {
        let mut keys: Vec<(Option<LinkId>, Probe)> = self
            .raw
            .keys()
            .filter_map(|k| match k {
                Key::Probe(l, p) => Some((l.clone(), p.clone())),
                Key::Metric(_) | Key::LinkMetric(..) => None,
            })
            .collect();
        for k in self.denied.keys() {
            if !keys.contains(k) {
                keys.push(k.clone());
            }
        }
        keys
    }

    pub fn last_sample(&self) -> Option<&Sample> {
        self.last_sample.as_ref()
    }

    /// Newest last; `None` marks a loss. Pads nothing: may return fewer than `n`.
    pub fn recent(&self, key: &Key, n: usize) -> Vec<Option<f32>> {
        self.raw
            .get(key)
            .map(|q| {
                q.iter()
                    .skip(q.len().saturating_sub(n))
                    .map(|(_, v)| *v)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The last `n` seconds up to `now`, oldest first, one slot a second: `None` when nothing
    /// was recorded that second (not measuring, or between Rounds), else the newest result,
    /// whose `None` is a loss. A Meter drawn from it shows a Pause as a Pause.
    pub fn by_second(&self, key: &Key, now: u64, n: usize) -> Vec<Option<Option<f32>>> {
        let mut out = vec![None; n];
        let first = (now + 1).saturating_sub(n as u64);
        if let Some(q) = self.raw.get(key) {
            for (at, v) in q.iter().rev().take_while(|(at, _)| *at >= first) {
                let i = (at - first) as usize;
                if i < n && out[i].is_none() {
                    out[i] = Some(*v);
                }
            }
        }
        out
    }

    /// The Probe's stats on its own Link over the recent window (`Limits::recent_window_s`)
    /// back from `now`; `None` while that window is empty.
    pub fn now(&self, probe: &Probe, now: u64) -> Option<ProbeStat> {
        self.now_on(self.link_of(probe), probe, now)
    }

    /// As `now`, on any Link.
    pub fn now_on(&self, link: Option<&LinkId>, probe: &Probe, now: u64) -> Option<ProbeStat> {
        if self.denied_on(link, probe, now) {
            return None;
        }
        let results: Vec<_> = self
            .raw
            .get(&Key::Probe(link.cloned(), probe.clone()))
            .map(|q| q.iter().copied().collect())
            .unwrap_or_default();
        probe_stats(&results, now, self.window_of(probe), self.limits.raw_s)
    }

    /// When `probe`'s newest result on `link` started, by its whole second.
    pub fn newest_on(&self, link: Option<&LinkId>, probe: &Probe) -> Option<u64> {
        let key = Key::Probe(link.cloned(), probe.clone());
        self.raw.get(&key)?.iter().map(|r| r.0).max()
    }

    /// One value for `probe` over the `window_secs` back from `now`, with the share of Probes lost.
    pub fn aggregate(&self, probe: &Probe, now: u64, window_secs: u64, agg: Aggregate) -> Summary {
        self.aggregate_on(self.link_of(probe), probe, now, window_secs, agg)
    }

    /// As `aggregate`, on any Link.
    pub fn aggregate_on(
        &self,
        link: Option<&LinkId>,
        probe: &Probe,
        now: u64,
        window_secs: u64,
        agg: Aggregate,
    ) -> Summary {
        let Some(q) = self.raw.get(&Key::Probe(link.cloned(), probe.clone())) else {
            return Summary::default();
        };
        let window: Vec<Option<f32>> = q
            .iter()
            .filter(|(t, _)| *t + window_secs > now)
            .map(|(_, v)| *v)
            .collect();
        let replies: Vec<f32> = window.iter().flatten().copied().collect();
        Summary {
            value: match agg {
                Aggregate::P50 => percentile(replies, 50),
                Aggregate::P95 => percentile(replies, 95),
                Aggregate::P99 => percentile(replies, 99),
                Aggregate::Avg => (!replies.is_empty())
                    .then(|| replies.iter().sum::<f32>() / replies.len() as f32),
                Aggregate::Max => replies.into_iter().reduce(f32::max),
            },
            loss: if window.is_empty() {
                0.0
            } else {
                1.0 - window.iter().flatten().count() as f32 / window.len() as f32
            },
        }
    }

    /// How long after its `at` a result can still arrive.
    pub fn grace_s(&self) -> u64 {
        self.limits.grace_s
    }

    /// The Probe stats window, `Limits::recent_window_s`.
    pub fn window_s(&self) -> u64 {
        self.limits.recent_window_s
    }

    /// The Hop rows for `trace` on its own Link.
    pub fn hops(&self, trace: &Probe) -> Vec<Hop> {
        let Some(track) = self
            .hops
            .get(&(self.link_of(trace).cloned(), trace.clone()))
        else {
            return vec![];
        };
        let sweeps: BTreeSet<u64> = track.iter().flat_map(|t| &t.rtts).map(|r| r.0).collect();
        let oldest = sweeps.len().saturating_sub(self.limits.hop_window);
        let sweeps: Vec<u64> = sweeps.into_iter().skip(oldest).collect();
        track
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let replies: Vec<f32> = t.rtts.iter().filter_map(|r| r.1).collect();
                let sent = t.rtts.len() as u32;
                Hop {
                    ttl: i as u8 + 1,
                    addr: t.addr,
                    sent,
                    loss: if sent == 0 {
                        0.0
                    } else {
                        1.0 - replies.len() as f32 / sent as f32
                    },
                    last_ms: t.rtts.back().and_then(|r| r.1),
                    best_ms: replies.iter().copied().reduce(f32::min),
                    avg_ms: (!replies.is_empty())
                        .then(|| replies.iter().sum::<f32>() / replies.len() as f32),
                    worst_ms: replies.iter().copied().reduce(f32::max),
                    rtts: {
                        let mut rtts = vec![None; sweeps.len()];
                        for (at, rtt) in &t.rtts {
                            if let Ok(i) = sweeps.binary_search(at) {
                                rtts[i] = *rtt;
                            }
                        }
                        rtts
                    },
                }
            })
            .collect()
    }

    /// The points of `range` for `key` at `now`, from the range's one source (spec
    /// `rules/history.md`, Graph ranges).
    pub fn series(&self, key: &Key, range: Range, now: u64, agg: Aggregate) -> Vec<GraphPoint> {
        self.series_of(std::slice::from_ref(key), range, now, agg)
    }

    /// Every (Link, Probe) with results in `range`, from Raw and, for longer ranges, the source
    /// Archive; and every one the OS refused to send lately.
    pub fn probe_keys(&self, range: Range, now: u64) -> Vec<(Option<LinkId>, Probe)> {
        let from = range.span_s().map_or(0, |s| now.saturating_sub(s));
        let mut keys: Vec<(Option<LinkId>, Probe)> = self
            .raw
            .iter()
            .filter(|(_, v)| v.iter().any(|(at, _)| *at >= from))
            .filter_map(|(k, _)| match k {
                Key::Probe(l, p) => Some((l.clone(), p.clone())),
                Key::Metric(_) | Key::LinkMetric(..) => None,
            })
            .collect();
        for (l, p) in self.denied.keys() {
            if self.denied_on(l.as_ref(), p, now) && !keys.contains(&(l.clone(), p.clone())) {
                keys.push((l.clone(), p.clone()));
            }
        }
        let level = match range.source() {
            range::Source::Raw => return keys,
            range::Source::A1 => 0,
            range::Source::A2 => 1,
            range::Source::A3 => 2,
        };
        for name in self.store.names_since(level, from) {
            if let Some(Key::Probe(l, p)) = Key::from_id(&name)
                && !keys.contains(&(l.clone(), p.clone()))
            {
                keys.push((l, p));
            }
        }
        keys
    }

    /// One graph of several keys' results together, as if they were one key: a Probe's on every
    /// Link it ran on. Raw results are pooled and Archive Rows merged, step by step.
    pub fn series_of(
        &self,
        keys: &[Key],
        range: Range,
        now: u64,
        agg: Aggregate,
    ) -> Vec<GraphPoint> {
        // Graph no step the writer hasn't reached, so a step never reads as written but empty.
        let now = if self.clock > 0 {
            now.min(self.clock)
        } else {
            now
        };
        let level = match range.source() {
            range::Source::Raw => 0,
            range::Source::A1 => 1,
            range::Source::A2 => 2,
            range::Source::A3 => 3,
        };
        let raw: Vec<(u64, Option<f32>)> = keys
            .iter()
            .filter_map(|k| self.raw.get(k))
            .flatten()
            .copied()
            .collect();
        let mut archives: [Archive; 3] = Default::default();
        for (i, a) in archives.iter_mut().enumerate() {
            a.step = self.limits.archives[i].0;
        }
        if level > 0 {
            let from = match range.span_s() {
                Some(span) => now.saturating_sub(span),
                None => 0,
            };
            archives[level - 1] = self.archive_of(level - 1, keys, from);
            // Steps the source hasn't written are built from the Archives below.
            for l in (0..level - 1).rev() {
                let from = self.cursors[l + 1]
                    .unwrap_or(0)
                    .min(now.saturating_sub(self.limits.archives[l + 1].0));
                archives[l] = self.archive_of(l, keys, from);
            }
        }
        let src = Sources {
            raw: &raw,
            pauses: &self.pauses,
            archives: [&archives[0], &archives[1], &archives[2]],
            g: self.limits.grace_s,
        };
        range::graph(range, now, &src, agg)
    }

    /// Rows of `keys` in Archive `level` from `from` on, merged where they share a step.
    fn archive_of(&self, level: usize, keys: &[Key], from: u64) -> Archive {
        let mut out = Archive {
            step: self.limits.archives[level].0,
            ..Default::default()
        };
        let mut rows: BTreeMap<u64, archive::Row> = BTreeMap::new();
        for k in keys {
            let a = self.archive(level, k, from);
            out.paused = a.paused;
            for (m, r) in a.rows {
                rows.entry(m).or_default().merge(&r);
            }
        }
        out.rows = rows.into_iter().collect();
        if keys.is_empty() {
            out.paused = self.store.paused(level, from);
        }
        out
    }

    /// Rows of `key` in Archive `level` from `from` on, from the cache or the store.
    fn archive(&self, level: usize, key: &Key, from: u64) -> Archive {
        let mut cache = self.cache.borrow_mut();
        if let Some(c) = cache.get(&(level, key.clone()))
            && c.generation == self.generation
            && c.from <= from
        {
            return c.archive.clone();
        }
        let archive = Archive {
            step: self.limits.archives[level].0,
            rows: self.store.rows(level, &key.id(), from),
            paused: self.store.paused(level, from),
        };
        cache.insert(
            (level, key.clone()),
            Cached {
                generation: self.generation,
                from,
                archive: archive.clone(),
            },
        );
        archive
    }

    /// Writes what is due and saves Raw, as a shutdown must.
    /// Forgets everything recorded, in memory and on disk. The followed Link stays, so
    /// recording goes on as before.
    pub fn clear(&mut self) {
        self.store.clear();
        self.raw.clear();
        self.pauses.clear();
        self.hops.clear();
        self.denied.clear();
        self.link_changes.clear();
        self.last_sample = None;
        self.unwritten.clear();
        self.unwritten_pauses.clear();
        self.unwritten_hops.clear();
        self.unwritten_links.clear();
        self.unwritten_episodes.clear();
        self.cursors = [None; 3];
        self.generation += 1;
        self.cache.borrow_mut().clear();
        self.storage = self
            .store
            .measure()
            .map(|(bytes, rows)| Storage { bytes, rows });
    }

    pub fn close(&mut self, now: u64) {
        self.maintain(now);
        self.write_raw();
    }

    /// Measured whenever an A1 step is written; `None` without a database.
    pub fn storage(&self) -> Option<Storage> {
        self.storage
    }

    /// Unix seconds of the oldest data held: the oldest A3 Row, else Raw.
    pub fn oldest(&self) -> Option<u64> {
        let raw = self
            .raw
            .values()
            .filter_map(|q| q.front().map(|(t, _)| *t))
            .min();
        match (self.store.oldest(2), raw) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// The user's All retention: A3's Rows kept.
    pub fn set_archive_days(&mut self, days: u32) {
        self.limits.archives[2].1 = days.max(1) as u64;
    }

    fn record(&mut self, key: Key, at: u64, v: Option<f32>) {
        if let Key::Probe(l, p) = &key
            && self
                .denied
                .get(&(l.clone(), p.clone()))
                .is_some_and(|&d| d <= at)
        {
            self.denied.remove(&(l.clone(), p.clone()));
        }
        if self.store.persistent() {
            self.unwritten.push((key.id(), at, v));
        }
        self.push(key, at, v);
    }

    fn push(&mut self, key: Key, at: u64, v: Option<f32>) {
        let q = self.raw.entry(key).or_default();
        // Rounds of different Probe Groups can report out of order; keep Raw in time order.
        let i = q.iter().rposition(|(t, _)| *t <= at).map_or(0, |i| i + 1);
        q.insert(i, (at, v));
    }

    /// Ages out Raw, writes every Archive step that is due, and saves Raw when it is time.
    fn maintain(&mut self, now: u64) {
        self.clock = self.clock.max(now);
        let now = self.clock;
        for level in 0..3 {
            self.write_due(level, now);
        }
        let keep = self.raw_floor();
        for q in self.raw.values_mut() {
            while q.front().is_some_and(|(t, _)| *t < keep) {
                q.pop_front();
            }
        }
        self.pauses.retain(|p| p.end > keep as f64);
        // Keep the change that set the oldest Raw's Link, and every later one.
        while self.link_changes.len() > 1 && self.link_changes[1].0 < keep {
            self.link_changes.pop_front();
        }
        if now >= self.raw_written_at + RAW_WRITE_S {
            self.write_raw();
        }
    }

    /// Saves an Episode with the next Raw write, replacing the one of the same rule and
    /// start. `body` is the Episode as JSON; History doesn't read it.
    pub fn save_episode(&mut self, rule: &str, start: u64, end: u64, body: String) {
        if !self.store.persistent() {
            return;
        }
        self.unwritten_episodes
            .retain(|(r, s, _, _)| !(r == rule && *s == start));
        self.unwritten_episodes
            .push((rule.to_string(), start, end, body));
    }

    /// Every Episode saved, as JSON, in the order they opened.
    pub fn stored_episodes(&self) -> Vec<String> {
        self.store.load_episodes()
    }

    /// An Episode that ended at or before this is no longer kept: A3 keeps no day it showed
    /// on (spec `rules/episodes.md`, Keeping).
    pub fn episode_floor(&self) -> u64 {
        let (step, rows) = self.limits.archives[2];
        self.clock.saturating_sub(rows * step)
    }

    /// The oldest `at` Raw keeps: `at > now − raw_s`, and every A1 step not yet written.
    fn raw_floor(&self) -> u64 {
        let floor = (self.clock + 1).saturating_sub(self.limits.raw_s);
        self.cursors[0].map_or(floor, |c| floor.min(c))
    }

    fn write_raw(&mut self) {
        let oldest = self.raw_floor().saturating_sub(1);
        self.store.write_raw(&store::RawWrite {
            results: &self.unwritten,
            pauses: &self.unwritten_pauses,
            hops: &self.unwritten_hops,
            links: &self.unwritten_links,
            episodes: &self.unwritten_episodes,
            episodes_oldest: self.episode_floor(),
            oldest,
            now: self.clock,
        });
        self.unwritten.clear();
        self.unwritten_pauses.clear();
        self.unwritten_hops.clear();
        self.unwritten_links.clear();
        self.unwritten_episodes.clear();
        self.raw_written_at = self.clock;
    }

    /// Writes each step of Archive `level` that is due by `now`, skipping stretches with nothing in them.
    fn write_due(&mut self, level: usize, now: u64) {
        let (step, rows) = self.limits.archives[level];
        let g = self.limits.grace_s;
        let first = if level == 0 {
            self.raw
                .values()
                .filter_map(|q| q.front().map(|(t, _)| *t))
                .min()
        } else {
            self.cursors[level - 1]
        };
        let Some(cursor) = self.cursors[level].or(first.map(|t| t / step * step)) else {
            return;
        };
        self.cursors[level] = Some(cursor);
        let mut wrote = false;
        while let Some(m) = self.cursors[level].filter(|m| written(*m, step, now, g)) {
            let next = self.next_data(level, m).map(|t| t / step * step);
            // The last step due is the one ending g s or more before now.
            let after_due = (now - g - step) / step * step + step;
            let target = next.unwrap_or(after_due).min(after_due);
            if target > m {
                self.cursors[level] = Some(target);
                continue;
            }
            self.write_step(level, m);
            self.cursors[level] = Some(m + step);
            wrote = true;
        }
        if wrote {
            // Rows go once `m + step ≤ now − rows × step` (spec `rules/history.md`, Archives).
            if let Some(limit) = now.checked_sub((rows + 1) * step) {
                self.store.retain(level, limit + 1);
            }
            self.generation += 1;
            if level == 0 {
                self.storage = self.measure();
            }
        }
    }

    /// The first time at or after `m` with anything for Archive `level` to write.
    fn next_data(&self, level: usize, m: u64) -> Option<u64> {
        if level > 0 {
            return self.store.next_step(level - 1, m);
        }
        let raw = self
            .raw
            .values()
            .filter_map(|q| q.iter().find(|(t, _)| *t >= m).map(|(t, _)| *t))
            .min();
        let paused = self
            .pauses
            .iter()
            .filter(|p| p.end > m as f64)
            .map(|p| (p.begin.max(m as f64)) as u64)
            .min();
        raw.into_iter().chain(paused).min()
    }

    fn write_step(&mut self, level: usize, m: u64) {
        let step = self.limits.archives[level].0;
        let (rows, paused): (Vec<(String, Row)>, f64) = if level == 0 {
            let rows = self
                .raw
                .iter()
                .filter_map(|(key, q)| {
                    let vs: Vec<Option<f32>> = q
                        .iter()
                        .filter(|(t, _)| (m..m + step).contains(t))
                        .map(|(_, v)| *v)
                        .collect();
                    (!vs.is_empty()).then(|| (key.id(), Row::of(&vs)))
                })
                .collect();
            (rows, paused_s(&self.pauses, m as f64, (m + step) as f64))
        } else {
            let rows = self
                .store
                .rows_in(level - 1, m, m + step)
                .into_iter()
                .map(|(key, rs)| {
                    let mut acc = Row::default();
                    for (_, r) in &rs {
                        acc.merge(r);
                    }
                    (key, acc)
                })
                .collect();
            let paused = self
                .store
                .paused(level - 1, m)
                .into_iter()
                .filter(|(x, _)| *x < m + step)
                .map(|(_, s)| s)
                .sum();
            (rows, paused)
        };
        self.store.write_step(level, m, &rows, paused, m + step);
    }

    fn measure(&self) -> Option<Storage> {
        let (bytes, rows) = self.store.measure()?;
        Some(Storage { bytes, rows })
    }
}

/// A Probe's stats window: `max(recent_window_s, 3 × interval)` (spec `rules/probe-stats.md`).
pub fn window_s(recent_window_s: u64, interval_s: f64) -> u64 {
    recent_window_s.max((3.0 * interval_s).ceil() as u64)
}

/// A Probe's stats from its `(at, rtt_ms)` results in arrival order, `None` a failure (spec
/// `rules/probe-stats.md`). The window is `at > now − window_s` and the
/// baseline spans Raw, `at > now − raw_s`, both back from `now` so results from before a Pause
/// age out. An empty window has no stats.
pub fn probe_stats(
    results: &[(u64, Option<f32>)],
    now: u64,
    window_s: u64,
    raw_s: u64,
) -> Option<ProbeStat> {
    let window: Vec<Option<f32>> = results
        .iter()
        .filter(|(t, _)| t + window_s > now)
        .map(|(_, v)| *v)
        .collect();
    let total = window.len();
    if total == 0 {
        return None;
    }
    let replies: Vec<f32> = window.iter().flatten().copied().collect();
    let raw: Vec<f32> = results
        .iter()
        .filter(|(t, _)| t + raw_s > now)
        .filter_map(|(_, v)| *v)
        .collect();
    let jitter = (replies.len() > 1).then(|| {
        replies.windows(2).map(|w| (w[1] - w[0]).abs()).sum::<f32>() / (replies.len() - 1) as f32
    });
    Some(ProbeStat {
        loss: 1.0 - replies.len() as f32 / total as f32,
        rtt_ms: percentile(replies, 50),
        // Lowest decile: what the path does when nothing is queued, so a long congestion
        // episode can't become "normal".
        baseline_ms: percentile(raw, 10),
        jitter_ms: jitter,
    })
}

/// Writes every Archive Row of every key to `out` as CSV, reading `db` through its own connection
/// so the engine keeps sampling. Returns the number of rows.
/// Which stored Rows an export or a series listing covers. Empty `series` means every one.
#[derive(Clone, Debug, Default)]
pub struct Filter {
    /// Unix seconds; a Row is in when its start is within `since..=until`.
    pub since: Option<u64>,
    pub until: Option<u64>,
    /// Globs over series names: `*` any run, `?` one character.
    pub series: Vec<String>,
    /// One archive's index (0 is the finest), or all of them.
    pub archive: Option<usize>,
}

impl Filter {
    fn names(&self, name: &str) -> bool {
        self.series.is_empty() || self.series.iter().any(|g| glob(g, name))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Csv,
    Jsonl,
}

/// What an export needs beyond the database to write each Row's record.
pub struct ExportNames<'a> {
    /// A1, A2 and A3's steps.
    pub steps: [u64; 3],
    /// A Link's interface name by its NET_LUID, while the adapter still exists.
    pub interface: &'a dyn Fn(u64) -> Option<String>,
}

/// Every stored Row `filter` admits as an Export Row (spec `rules/records.md`), in key,
/// interface, gateway, archive and start order. Reads through its own read-only connection
/// so it never waits on the writer (WAL). Returns how many Rows it wrote.
pub fn export(
    db: &Path,
    filter: &Filter,
    format: Format,
    names: &ExportNames,
    out: &mut dyn std::io::Write,
) -> std::io::Result<u64> {
    use std::io::Write;
    let err = |e: rusqlite::Error| std::io::Error::other(e);
    let c =
        Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(err)?;
    let mut stmt = c
        .prepare(
            "SELECT k.name, r.archive, r.m, r.n, r.lost, r.sum, r.min, r.max, r.sk FROM row r
             JOIN key k ON k.id = r.key
             WHERE r.m >= ?1 AND r.m <= ?2 AND (?3 < 0 OR r.archive = ?3)",
        )
        .map_err(err)?;
    let mut rows = stmt
        .query(rusqlite::params![
            filter.since.unwrap_or(0) as i64,
            filter.until.map_or(i64::MAX, |u| u as i64),
            filter.archive.map_or(-1, |a| a as i64),
        ])
        .map_err(err)?;
    let mut out_rows = Vec::new();
    while let Some(r) = rows.next().map_err(err)? {
        let name: String = r.get(0).map_err(err)?;
        // Rows written before a key's naming changed can't be named; they are left out.
        let Some(key) = Key::from_id(&name) else {
            continue;
        };
        let (series, link, network) = match &key {
            Key::Metric(m) => (format!("{}#{}", m.url(), m.series()), None, false),
            Key::Probe(l, p) => (format!("{p}#latency"), l.as_ref(), true),
            Key::LinkMetric(l, m) => (format!("{}#{}", m.url(), m.series()), Some(l), false),
        };
        if !filter.names(&series) {
            continue;
        }
        let m = store::row(r, 3).map_err(err)?;
        let archive = r.get::<_, i64>(1).map_err(err)? as usize;
        out_rows.push(records::Row {
            key: series,
            interface: link
                .map(|l| (names.interface)(l.luid).unwrap_or_else(|| format!("{:016x}", l.luid))),
            gateway: link.and_then(|l| l.gateway).map(|g| g.to_string()),
            archive: archive_name(archive).into(),
            start: r.get::<_, i64>(2).map_err(err)? as u64,
            step_s: names.steps.get(archive).copied().unwrap_or(0),
            n: m.n,
            lost: network.then_some(m.lost),
            sum: m.sum,
            min: m.min,
            max: m.max,
            avg: m.value(Aggregate::Avg),
            p50: m.value(Aggregate::P50),
            p95: m.value(Aggregate::P95),
            p99: m.value(Aggregate::P99),
        });
    }
    out_rows.sort_by(|a, b| {
        (&a.key, &a.interface, &a.gateway, &a.archive, a.start).cmp(&(
            &b.key,
            &b.interface,
            &b.gateway,
            &b.archive,
            b.start,
        ))
    });
    let mut w = std::io::BufWriter::new(out);
    if format == Format::Csv {
        writeln!(w, "{}", records::ROW_COLUMNS.join(","))?;
    }
    for r in &out_rows {
        match format {
            Format::Csv => w.write_all(r.csv().as_bytes())?,
            Format::Jsonl => writeln!(w, "{}", r.json())?,
        }
    }
    w.flush()?;
    Ok(out_rows.len() as u64)
}

fn archive_name(i: usize) -> &'static str {
    ["A1", "A2", "A3"].get(i).copied().unwrap_or("?")
}

/// One series' stored Rows in one archive.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Span {
    pub series: String,
    pub archive: &'static str,
    pub first: u64,
    pub last: u64,
    pub rows: u64,
}

/// What History holds, per series and archive, within `filter`.
pub fn spans(db: &Path, filter: &Filter) -> std::io::Result<Vec<Span>> {
    let err = |e: rusqlite::Error| std::io::Error::other(e);
    let c =
        Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(err)?;
    let mut stmt = c
        .prepare(
            "SELECT k.name, r.archive, MIN(r.m), MAX(r.m), COUNT(*) FROM row r
             JOIN key k ON k.id = r.key
             WHERE r.m >= ?1 AND r.m <= ?2 AND (?3 < 0 OR r.archive = ?3)
             GROUP BY k.name, r.archive ORDER BY k.name, r.archive",
        )
        .map_err(err)?;
    let rows = stmt
        .query_map(
            rusqlite::params![
                filter.since.unwrap_or(0) as i64,
                filter.until.map_or(i64::MAX, |u| u as i64),
                filter.archive.map_or(-1, |a| a as i64),
            ],
            |r| {
                Ok(Span {
                    series: r.get(0)?,
                    archive: archive_name(r.get::<_, i64>(1)? as usize),
                    first: r.get::<_, i64>(2)? as u64,
                    last: r.get::<_, i64>(3)? as u64,
                    rows: r.get::<_, i64>(4)? as u64,
                })
            },
        )
        .map_err(err)?;
    let mut out = Vec::new();
    for s in rows {
        let s = s.map_err(err)?;
        if filter.names(&s.series) {
            out.push(s);
        }
    }
    Ok(out)
}

/// `*` matches any run of characters and `?` one; everything else matches itself.
pub fn glob(pattern: &str, s: &str) -> bool {
    let (p, s): (Vec<char>, Vec<char>) = (pattern.chars().collect(), s.chars().collect());
    let (mut pi, mut si, mut star, mut mark) = (0, 0, None, 0);
    while si < s.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == s[si]) {
            pi += 1;
            si += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = si;
            pi += 1;
        } else if let Some(st) = star {
            pi = st + 1;
            mark += 1;
            si = mark;
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|&c| c == '*')
}

/// `secs` as ISO 8601 UTC, to the minute.
pub fn utc_string(secs: u64) -> String {
    utc(secs)
}

/// ISO 8601 UTC, from Howard Hinnant's days-to-civil algorithm (https://howardhinnant.github.io/date_algorithms.html).
fn utc(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:00Z",
        rem / 3600,
        rem % 3600 / 60
    )
}

/// The X-th percentile of `v`: sorted, the element at `⌊(n − 1) × X / 100⌋` in integer
/// arithmetic, the one rank every percentile uses (spec `rules/probe-stats.md`).
fn percentile(mut v: Vec<f32>, x: usize) -> Option<f32> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(f32::total_cmp);
    Some(v[(v.len() - 1) * x / 100])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits() -> Limits {
        Limits {
            raw_s: 7200,
            archives: [(300, 288), (3600, 168), (86_400, 365)],
            hop_window: 60,
            recent_window_s: 30,
            grace_s: 2,
            settle_s: 2.0,
            wake_delay_s: 10.0,
        }
    }

    fn probe() -> Probe {
        "icmp://1.1.1.1".parse().unwrap()
    }

    fn key() -> Key {
        Key::Probe(None, probe())
    }

    fn feed(h: &mut History, from: u64, to: u64, f: impl Fn(u64) -> Option<f32>) {
        for t in from..to {
            h.record_probe(&ProbeResult {
                probe: probe(),
                at: t,
                rtt_ms: f(t),
            });
        }
    }

    /// A temporary database path, removed when dropped.
    struct TempDb(std::path::PathBuf);

    impl TempDb {
        fn new(name: &str) -> TempDb {
            let p = std::env::temp_dir().join(format!("bg-{name}-{}.db", std::process::id()));
            for ext in ["", "-wal", "-shm"] {
                let _ = std::fs::remove_file(format!("{}{ext}", p.display()));
            }
            TempDb(p)
        }
    }

    impl Drop for TempDb {
        fn drop(&mut self) {
            for ext in ["", "-wal", "-shm"] {
                let _ = std::fs::remove_file(format!("{}{ext}", self.0.display()));
            }
        }
    }

    /// One to two hours before now, on the hour: reopening keeps it in Raw, and the tests' few
    /// minutes of results write A1 Rows but never an A2 one, whatever the wall clock says.
    fn recent_start() -> u64 {
        (model::now() - 3600) / 3600 * 3600
    }

    #[test]
    fn aggregate_over_window() {
        let mut h = History::open(None, limits());
        feed(&mut h, 1000, 1300, |t| {
            (t % 10 != 0).then_some((t % 100) as f32)
        });
        let a = |agg, w| h.aggregate(&probe(), 1299, w, agg).value;
        assert_eq!(a(Aggregate::Max, 300), Some(99.0));
        assert_eq!(a(Aggregate::Max, 20), Some(99.0));
        assert_eq!(a(Aggregate::Max, 5), Some(99.0));
        assert_eq!(a(Aggregate::P50, 300), Some(49.0));
        assert_eq!(a(Aggregate::P95, 300), Some(95.0));
        assert_eq!(a(Aggregate::Avg, 10), Some(95.0));
        let loss = h.aggregate(&probe(), 1299, 300, Aggregate::P50).loss;
        assert!((loss - 0.1).abs() < 1e-6);
    }

    #[test]
    fn stat_reports_loss_and_baseline() {
        let mut h = History::open(None, limits());
        feed(&mut h, 0, 600, |_| Some(10.0));
        feed(&mut h, 600, 630, |t| (t % 2 == 0).then_some(80.0));
        let s = h.now(&probe(), 629).unwrap();
        assert!((s.loss - 0.5).abs() < 0.01, "{s:?}");
        assert_eq!(s.rtt_ms, Some(80.0));
        assert_eq!(s.baseline_ms, Some(10.0));
    }

    #[test]
    fn raw_keeps_two_hours() {
        let mut h = History::open(None, limits());
        feed(&mut h, 0, 3 * 3600, |_| Some(1.0));
        let kept = h.recent(&key(), usize::MAX).len() as u64;
        // Two hours, plus the A1 step not yet written and its grace.
        assert!((7200..7200 + 300 + 2).contains(&kept), "{kept}");
    }

    #[test]
    fn closed_points_never_change() {
        let mut h = History::open(None, limits());
        feed(&mut h, 0, 3600, |t| Some((t % 97) as f32));
        let before = h.series(&key(), Range::Day, 3600, Aggregate::P95);
        feed(&mut h, 3600, 4800, |t| Some((t % 89) as f32));
        let after = h.series(&key(), Range::Day, 4800, Aggregate::P95);
        let closed: Vec<_> = before.iter().filter(|p| !p.provisional).collect();
        assert_eq!(closed.len(), 11);
        for p in closed {
            assert_eq!(after.iter().find(|q| q.at == p.at), Some(p));
        }
    }

    #[test]
    fn archives_build_up_and_a3_serves_all() {
        let mut h = History::open(None, limits());
        // Every 10 s for three days.
        for t in (0..3 * 86_400).step_by(10) {
            h.record_probe(&ProbeResult {
                probe: probe(),
                at: t,
                rtt_ms: Some(20.0),
            });
        }
        let week = h.series(&key(), Range::Week, 3 * 86_400, Aggregate::Max);
        assert_eq!(week.iter().filter(|p| !p.provisional).count(), 71);
        let all = h.series(&key(), Range::All, 3 * 86_400, Aggregate::Max);
        assert_eq!(all.len(), 3);
        assert_eq!(all[0].value, Some(20.0));
        assert!(all[2].provisional);
        assert_eq!(h.oldest(), Some(0));
    }

    #[test]
    fn raw_and_archives_survive_a_kill() {
        let db = TempDb::new("kill");
        let t0 = recent_start();
        // Both launches at fixed times: one at the wall clock could land past Raw's two hours
        // when the test starts in an hour's last seconds.
        {
            let mut h = History::open_at(Some(&db.0), limits(), (t0 - 10) as f64, false);
            feed(&mut h, t0, t0 + 900, |_| Some(12.0));
            // Dropped without close, as a kill or hibernate leaves it.
        }
        let h = History::open_at(Some(&db.0), limits(), (t0 + 901) as f64, false);
        // Raw reached disk within RAW_WRITE_S of the last result.
        let kept = h.recent(&key(), usize::MAX).len() as u64;
        assert!(kept + RAW_WRITE_S >= 900, "{kept}");
        let day = h.series(&key(), Range::Day, t0 + 900, Aggregate::Max);
        assert_eq!(day.iter().filter(|p| !p.provisional).count(), 2);
        // The kill left a Pause from the newest result on, so later buckets are Paused.
        assert!(
            day.iter()
                .all(|p| p.value == Some(12.0) || p.state == State::Paused)
        );
    }

    #[test]
    fn clearing_empties_memory_and_disk() {
        let db = TempDb::new("clear");
        let t0 = recent_start();
        {
            let mut h = History::open_at(Some(&db.0), limits(), (t0 - 10) as f64, false);
            feed(&mut h, t0, t0 + 900, |_| Some(12.0));
            h.clear();
            assert!(h.recent(&key(), usize::MAX).is_empty());
            assert!(h.oldest().is_none());
            // Recording goes on after a clear.
            feed(&mut h, t0 + 1000, t0 + 1010, |_| Some(7.0));
            assert_eq!(h.recent(&key(), usize::MAX).len(), 10);
            h.close(t0 + 1010);
        }
        let h = History::open_at(Some(&db.0), limits(), (t0 + 1011) as f64, false);
        let kept = h.recent(&key(), usize::MAX);
        assert_eq!(kept.len(), 10, "only what came after the clear");
        assert!(kept.iter().all(|v| *v == Some(7.0)));
        let day = h.series(&key(), Range::Day, t0 + 1011, Aggregate::Max);
        assert!(
            day.iter().all(|p| p.value != Some(12.0)),
            "no Archive rows from before"
        );
    }

    #[test]
    fn a_restart_writes_the_steps_it_missed() {
        let db = TempDb::new("restart");
        let t0 = recent_start();
        {
            let mut h = History::open_at(Some(&db.0), limits(), (t0 - 10) as f64, false);
            feed(&mut h, t0, t0 + 250, |_| Some(5.0));
            h.close(t0 + 250);
        }
        let mut h = History::open_at(Some(&db.0), limits(), (t0 + 700) as f64, false);
        feed(&mut h, t0 + 700, t0 + 701, |_| Some(5.0));
        let day = h.series(&key(), Range::Day, t0 + 701, Aggregate::Max);
        let first = day.first().unwrap();
        assert_eq!((first.at, first.provisional), (t0, false));
    }

    #[test]
    fn an_older_database_starts_empty() {
        let db = TempDb::new("old");
        {
            let c = Connection::open(&db.0).unwrap();
            c.execute_batch("CREATE TABLE minute (key INTEGER, minute INTEGER);")
                .unwrap();
        }
        let _h = History::open(Some(&db.0), limits());
        let c = Connection::open(&db.0).unwrap();
        let minute: i64 = c
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE name = 'minute'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(minute, 0);
    }

    #[test]
    fn storage_is_measured_and_estimated() {
        let db = TempDb::new("size");
        let mut h = History::open(Some(&db.0), limits());
        let t0 = recent_start();
        feed(&mut h, t0, t0 + 610, |t| Some((t % 7) as f32));
        let s = h.storage().unwrap();
        assert_eq!(s.rows, 2);
        assert!(s.bytes > 0);
        let rows = 288 + 168 + 7;
        assert_eq!(
            estimate_bytes(20, &limits(), 7, Some(s)),
            (20.0 * rows as f64 * 94.0) as u64
        );
        let big = Storage {
            bytes: 2_000_000,
            rows: 20_000,
        };
        assert_eq!(estimate_bytes(10, &limits(), 1, Some(big)), 457 * 10 * 100);
    }

    #[test]
    fn a_round_that_a_pause_cuts_records_nothing() {
        let mut h = History::open(None, limits());
        feed(&mut h, 100, 110, |_| Some(5.0));
        h.begin_pause(110.5);
        assert!(h.cut(110.2, 110.9));
        assert!(!h.cut(109.2, 110.4));
        h.end_pause(200.0);
        assert!(h.cut(199.5, 200.5), "a Round started in the settle time");
        assert!(!h.cut(200.0, 200.6));
    }

    #[test]
    fn the_last_pause_ends_with_its_settle_time() {
        // A first launch is a Pause too: from the launch to the settle time after it.
        let mut h = History::open_at(None, limits(), 0.0, false);
        assert_eq!(h.pause_end(), Some(2.0));
        h.begin_pause(100.0);
        assert_eq!(h.pause_end(), Some(f64::INFINITY));
        h.end_pause(160.0);
        assert_eq!(h.pause_end(), Some(160.0));
    }

    #[test]
    fn a_kill_leaves_a_pause_from_the_newest_result_to_launch_plus_settle() {
        let db = TempDb::new("kill-pause");
        let t0 = recent_start();
        {
            let mut h = History::open_at(Some(&db.0), limits(), (t0 - 10) as f64, false);
            feed(&mut h, t0, t0 + 20, |_| Some(5.0));
            // Dropped without close: only what reached disk survives.
        }
        let launch = (t0 + 400) as f64 + 0.5;
        let h = History::open_at(Some(&db.0), limits(), launch, false);
        // The first launch's Pause, then the kill's.
        let p = &h.pauses()[1..];
        assert_eq!(p.len(), 1);
        // The second after the newest result on disk, which is at most RAW_WRITE_S old.
        let begin = p[0].begin as u64;
        assert!((t0 + 20 - RAW_WRITE_S..=t0 + 20).contains(&begin), "{p:?}");
        assert_eq!(p[0].end, launch + 2.0);
    }

    #[test]
    fn a_launch_at_sign_in_pauses_for_the_wake_delay() {
        let h = History::open_at(None, limits(), 1000.5, true);
        assert_eq!(
            h.pauses(),
            [Pause {
                begin: 1000.5,
                end: 1010.5
            }]
        );
    }

    #[test]
    fn a_first_launch_begins_with_a_pause() {
        let h = History::open_at(None, limits(), 1000.5, false);
        assert_eq!(
            h.pauses(),
            [Pause {
                begin: 1000.5,
                end: 1002.5
            }]
        );
    }

    #[test]
    fn a_kill_after_an_offline_stretch_keeps_that_stretch_measured() {
        let db = TempDb::new("offline-kill");
        let t0 = recent_start();
        {
            let mut h = History::open_at(Some(&db.0), limits(), (t0 - 10) as f64, false);
            feed(&mut h, t0, t0 + 20, |_| Some(5.0));
            // Offline: nothing to record, but measuring goes on.
            for t in t0 + 20..t0 + 120 {
                h.alive(t);
            }
        }
        let h = History::open_at(Some(&db.0), limits(), (t0 + 400) as f64, false);
        let begin = h.pauses()[1].begin as u64;
        assert!(
            (t0 + 120 - RAW_WRITE_S..=t0 + 120).contains(&begin),
            "{begin}"
        );
    }

    #[test]
    fn a_shutdown_pause_ends_at_the_next_launch_plus_settle() {
        let db = TempDb::new("shutdown-pause");
        let t0 = recent_start();
        {
            let mut h = History::open_at(Some(&db.0), limits(), (t0 - 10) as f64, false);
            feed(&mut h, t0, t0 + 20, |_| Some(5.0));
            h.begin_pause((t0 + 20) as f64 + 0.25);
            h.close(t0 + 20);
        }
        let launch = (t0 + 600) as f64;
        let h = History::open_at(Some(&db.0), limits(), launch, false);
        assert_eq!(
            h.pauses()[1..],
            vec![Pause {
                begin: (t0 + 20) as f64 + 0.25,
                end: launch + 2.0
            }]
        );
    }

    #[test]
    fn a_long_pause_draws_as_paused() {
        let mut h = History::open(None, limits());
        feed(&mut h, 0, 600, |_| Some(5.0));
        h.begin_pause(600.0);
        h.end_pause(2400.0);
        feed(&mut h, 2400, 3000, |_| Some(5.0));
        let day = h.series(&key(), Range::Day, 3000, Aggregate::Max);
        let paused: Vec<u64> = day
            .iter()
            .filter(|p| p.state == State::Paused)
            .map(|p| p.at)
            .collect();
        assert_eq!(paused, (600..2400).step_by(300).collect::<Vec<_>>());
    }

    #[test]
    fn by_second_leaves_unmeasured_seconds_empty() {
        let mut h = History::open(None, limits());
        feed(&mut h, 100, 103, |t| (t != 101).then_some(t as f32));
        feed(&mut h, 106, 108, |t| Some(t as f32));
        let got = h.by_second(&key(), 107, 8);
        let want = [
            Some(Some(100.0)),
            Some(None),
            Some(Some(102.0)),
            None,
            None,
            None,
            Some(Some(106.0)),
            Some(Some(107.0)),
        ];
        assert_eq!(got, want);
    }

    fn link(luid: u64) -> LinkId {
        LinkId {
            luid,
            gateway: Some("192.168.1.1".parse().unwrap()),
            gateway_mac: None,
        }
    }

    fn on(h: &mut History, l: &LinkId, from: u64, to: u64, rtt: f32) {
        for t in from..to {
            let r = ProbeResult {
                probe: probe(),
                at: t,
                rtt_ms: Some(rtt),
            };
            h.record_round(Some(l), &[r], &[]);
        }
    }

    #[test]
    fn each_link_keeps_its_own_results_and_the_followed_one_speaks() {
        let mut h = History::open(None, limits());
        let (wifi, eth) = (link(1), link(2));
        on(&mut h, &wifi, 0, 30, 10.0);
        on(&mut h, &eth, 0, 30, 50.0);
        h.set_followed(Some(eth.clone()), 29);
        assert_eq!(h.now(&probe(), 29).unwrap().rtt_ms, Some(50.0));
        assert_eq!(
            h.now_on(Some(&wifi), &probe(), 29).unwrap().rtt_ms,
            Some(10.0)
        );
        assert_eq!(h.probes(), [probe()]);
        let mut all = h.series_keys();
        all.sort_by_key(|(l, _)| l.clone());
        assert_eq!(all, [(Some(wifi), probe()), (Some(eth), probe())]);
    }

    #[test]
    fn a_probe_set_to_an_adapter_reads_that_link_not_the_followed_one() {
        let mut h = History::open(None, limits());
        let (wifi, eth) = (link(1), link(2));
        h.set_followed(Some(wifi.clone()), 0);
        h.set_adapters([("Ethernet".to_string(), eth.clone())].into());
        let trace = |u: &str| u.parse::<Probe>().unwrap();
        let (auto, pinned) = (
            trace("trace://1.1.1.1"),
            trace("trace://1.1.1.1?via=Ethernet"),
        );
        for (id, trace, rtt) in [(&wifi, &auto, 10.0), (&eth, &pinned, 30.0)] {
            let r = ProbeResult {
                probe: trace.clone(),
                at: 5,
                rtt_ms: Some(rtt),
            };
            let hop = HopResult {
                trace: trace.clone(),
                at: 5,
                ttl: 1,
                addr: None,
                rtt_ms: Some(rtt),
                reached: true,
            };
            h.record_round(Some(id), &[r], &[hop]);
        }
        assert_eq!(h.now(&auto, 5).unwrap().rtt_ms, Some(10.0));
        assert_eq!(h.now(&pinned, 5).unwrap().rtt_ms, Some(30.0));
        assert_eq!(h.hops(&auto)[0].last_ms, Some(10.0));
        assert_eq!(h.hops(&pinned)[0].last_ms, Some(30.0));

        h.set_adapters(HashMap::new());
        assert!(h.hops(&pinned).is_empty(), "its adapter is gone");
        assert!(h.now(&pinned, 5).is_none(), "never the followed Link's");
    }

    #[test]
    fn a_slow_probe_set_to_an_adapter_keeps_its_window() {
        let mut h = History::open(None, limits());
        let pinned: Probe = "icmp://1.1.1.1?via=Ethernet".parse().unwrap();
        h.set_intervals([(probe(), 1.0), (pinned.clone(), 20.0)].into());
        assert_eq!(h.window_of(&pinned), 60);
    }

    #[test]
    fn a_slow_probe_s_window_spans_three_rounds() {
        let mut h = History::open(None, limits());
        let wifi = link(1);
        h.set_followed(Some(wifi.clone()), 0);
        h.set_intervals([(probe(), 20.0)].into());
        for (at, rtt) in [(0, Some(10.0)), (20, None), (40, Some(12.0))] {
            let r = ProbeResult {
                probe: probe(),
                at,
                rtt_ms: rtt,
            };
            h.record_round(Some(&wifi), &[r], &[]);
        }
        let st = h.now(&probe(), 40).unwrap();
        assert!(
            (st.loss - 1.0 / 3.0).abs() < 1e-6,
            "60 s back holds all three"
        );
    }

    #[test]
    fn a_denied_probe_has_no_stats_and_says_so_until_it_is_sent_again() {
        let mut h = History::open(None, limits());
        let wifi = link(1);
        on(&mut h, &wifi, 0, 10, 10.0);
        h.record_denied(Some(&wifi), &probe(), 11);
        assert!(h.denied_on(Some(&wifi), &probe(), 12));
        assert_eq!(
            h.now_on(Some(&wifi), &probe(), 12),
            None,
            "absent from the Verdict"
        );
        on(&mut h, &wifi, 13, 14, 10.0);
        assert!(!h.denied_on(Some(&wifi), &probe(), 14));
        assert!(h.now_on(Some(&wifi), &probe(), 14).is_some());
    }

    #[test]
    fn a_probe_denied_from_the_start_still_has_a_line() {
        let mut h = History::open(None, limits());
        let wifi = link(1);
        h.record_denied(Some(&wifi), &probe(), 5);
        assert_eq!(h.series_keys(), [(Some(wifi.clone()), probe())]);
        assert!(h.denied_on(Some(&wifi), &probe(), 5 + limits().recent_window_s));
        assert!(!h.denied_on(Some(&wifi), &probe(), 6 + limits().recent_window_s));
    }

    #[test]
    fn a_link_key_round_trips_through_its_id() {
        let k = Key::Probe(Some(link(0xabc)), probe());
        assert_eq!(Key::from_id(&k.id()), Some(k));
        let k = Key::Probe(None, probe());
        assert_eq!(Key::from_id(&k.id()), Some(k));
        let with_mac = LinkId {
            gateway_mac: Some([0x00, 0x1a, 0x2b, 0x3c, 0x4d, 0x5e]),
            ..link(0xabc)
        };
        let k = Key::Probe(Some(with_mac), probe());
        assert!(
            k.id().ends_with("@192.168.1.1/00-1a-2b-3c-4d-5e"),
            "{}",
            k.id()
        );
        assert_eq!(Key::from_id(&k.id()), Some(k));
    }

    #[test]
    fn hop_rows_and_link_changes_survive_a_restart() {
        let db = TempDb::new("hops");
        let t0 = recent_start();
        let wifi = link(7);
        let hop = |at, ttl, rtt| HopResult {
            trace: probe(),
            at,
            ttl,
            addr: Some(format!("10.0.0.{ttl}").parse().unwrap()),
            rtt_ms: rtt,
            reached: ttl == 2,
        };
        {
            let mut h = History::open_at(Some(&db.0), limits(), (t0 - 10) as f64, false);
            h.set_followed(Some(wifi.clone()), t0);
            for t in t0..t0 + 20 {
                h.record_round(Some(&wifi), &[], &[hop(t, 1, Some(1.0)), hop(t, 2, None)]);
            }
            h.close(t0 + 20);
        }
        let mut h = History::open_at(Some(&db.0), limits(), (t0 + 30) as f64, false);
        assert_eq!(h.link_changes(), [(t0, Some(wifi.clone()))]);
        h.set_followed(Some(wifi), t0 + 30);
        let rows = h.hops(&probe());
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].sent, rows[0].loss), (20, 0.0));
        assert_eq!((rows[1].sent, rows[1].loss), (20, 1.0));
    }

    #[test]
    fn a_probe_draws_as_one_line_across_the_links_it_ran_on() {
        let mut h = History::open(None, limits());
        h.set_followed(Some(link(1)), 0);
        feed(&mut h, 0, 600, |_| Some(5.0));
        h.set_followed(Some(link(2)), 600);
        feed(&mut h, 600, 1200, |_| Some(9.0));
        assert_eq!(h.probe_keys(Range::Min1, 1200).len(), 1);
        let keys: Vec<Key> = h
            .probe_keys(Range::Day, 1200)
            .into_iter()
            .map(|(l, p)| Key::Probe(l, p))
            .collect();
        assert_eq!(keys.len(), 2);
        for range in [Range::Hour, Range::Day] {
            let line: Vec<(u64, Option<f64>)> = h
                .series_of(&keys, range, 1200, Aggregate::Max)
                .iter()
                .filter(|p| p.at % 300 == 0)
                .map(|p| (p.at, p.value))
                .collect();
            assert!(line.contains(&(0, Some(5.0))), "{range:?} {line:?}");
            assert!(line.contains(&(900, Some(9.0))), "{range:?} {line:?}");
        }
    }

    #[test]
    fn followed_link_changes_are_kept_for_markers() {
        let mut h = History::open(None, limits());
        h.set_followed(Some(link(1)), 100);
        h.set_followed(Some(link(1)), 110);
        h.set_followed(Some(link(2)), 120);
        assert_eq!(
            h.link_changes(),
            [(100, Some(link(1))), (120, Some(link(2)))]
        );
    }

    #[test]
    fn utc_formats_known_dates() {
        assert_eq!(utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(utc(1_800_000_000), "2027-01-15T08:00:00Z");
        assert_eq!(utc(951_782_400), "2000-02-29T00:00:00Z");
    }

    fn names() -> ExportNames<'static> {
        ExportNames {
            steps: [300, 3600, 86_400],
            interface: &|luid| (luid == 7).then(|| "Wi-Fi".to_string()),
        }
    }

    fn exported(db: &Path, f: &Filter, format: Format) -> (u64, String) {
        let mut out = Vec::new();
        let n = export(db, f, format, &names(), &mut out).unwrap();
        (n, String::from_utf8(out).unwrap())
    }

    #[test]
    fn episodes_outlive_a_restart_until_a3_drops_their_day() {
        let db = TempDb::new("episodes");
        let t0 = recent_start();
        let mut h = History::open(Some(&db.0), limits());
        h.save_episode("isp-loss", t0, t0 + 5, "first".into());
        h.save_episode("isp-loss", t0, t0 + 9, "updated".into());
        h.save_episode("paging", 1, 2, "too old".into());
        h.close(t0 + 10);
        let h = History::open(Some(&db.0), limits());
        assert_eq!(h.stored_episodes(), vec!["updated".to_string()]);
    }

    #[test]
    fn export_writes_every_row() {
        let db = TempDb::new("export");
        let mut h = History::open(Some(&db.0), limits());
        let t0 = recent_start();
        feed(&mut h, t0, t0 + 610, |t| {
            (t % 30 != 0).then_some((t % 7) as f32)
        });
        let (n, csv) = exported(&db.0, &Filter::default(), Format::Csv);
        assert_eq!(n, 2);
        assert_eq!(csv.lines().next().unwrap(), records::ROW_COLUMNS.join(","));
        let first = csv.lines().nth(1).unwrap();
        assert!(
            first.starts_with("row,icmp://1.1.1.1#latency,,,A1,"),
            "{first}"
        );
        assert!(first.contains(",300,290,10,"), "{first}");
    }

    #[test]
    fn an_exported_row_names_its_link() {
        let db = TempDb::new("export-link");
        let mut h = History::open(Some(&db.0), limits());
        let t0 = recent_start();
        for t in t0..t0 + 310 {
            let r = ProbeResult {
                probe: probe(),
                at: t,
                rtt_ms: Some(12.0),
            };
            h.record_round(Some(&link(7)), &[r], &[]);
        }
        drop(h);
        let (_, jsonl) = exported(&db.0, &Filter::default(), Format::Jsonl);
        let row: serde_json::Value = serde_json::from_str(jsonl.lines().next().unwrap()).unwrap();
        assert_eq!(row["record"], "row");
        assert_eq!(row["key"], "icmp://1.1.1.1#latency");
        assert_eq!(row["interface"], "Wi-Fi");
        assert_eq!(row["gateway"], "192.168.1.1");
        assert_eq!(row["step_s"], 300);
        assert_eq!(row["lost"], 0);
        // An adapter that is gone is named by its NET_LUID.
        let gone = ExportNames {
            steps: [300, 3600, 86_400],
            interface: &|_| None,
        };
        let mut out = Vec::new();
        export(&db.0, &Filter::default(), Format::Csv, &gone, &mut out).unwrap();
        let line = String::from_utf8(out)
            .unwrap()
            .lines()
            .nth(1)
            .unwrap()
            .to_string();
        assert!(
            line.starts_with("row,icmp://1.1.1.1#latency,0000000000000007,192.168.1.1,A1,"),
            "{line}"
        );
    }

    #[test]
    fn export_filters_by_time_series_and_archive_and_writes_jsonl() {
        let db = TempDb::new("export-filter");
        let mut h = History::open(Some(&db.0), limits());
        let t0 = recent_start();
        feed(&mut h, t0, t0 + 610, |t| Some((t % 7) as f32));
        drop(h);
        let all = Filter::default();
        let (n, out) = exported(&db.0, &all, Format::Jsonl);
        assert_eq!(n, 2);
        let first: serde_json::Value = serde_json::from_str(out.lines().next().unwrap()).unwrap();
        assert_eq!(first["key"], "icmp://1.1.1.1#latency");
        assert_eq!(first["archive"], "A1");
        assert_eq!(first["start"], utc(t0));
        let none = |f: Filter| exported(&db.0, &f, Format::Csv).0;
        let since = Filter {
            since: Some(t0 + 1),
            ..Filter::default()
        };
        assert_eq!(none(since), 1);
        let other = Filter {
            series: vec!["cpu://*".into()],
            ..Filter::default()
        };
        assert_eq!(none(other), 0);
        let probes = Filter {
            series: vec!["icmp://*".into()],
            archive: Some(0),
            ..Filter::default()
        };
        assert_eq!(none(probes), 2);
        let coarse = Filter {
            archive: Some(2),
            ..Filter::default()
        };
        assert_eq!(none(coarse), 0);
        let spans = spans(&db.0, &all).unwrap();
        assert_eq!(spans.len(), 1);
        assert_eq!(
            (
                spans[0].archive,
                spans[0].first,
                spans[0].last,
                spans[0].rows
            ),
            ("A1", t0, t0 + 300, 2)
        );
    }

    #[test]
    fn globs() {
        assert!(glob("icmp://*", "icmp://1.1.1.1#latency"));
        assert!(glob("*1.1.1.1*", "icmp://1.1.1.1#latency on x"));
        assert!(glob("cpu://#?usy", "cpu://#busy"));
        assert!(!glob("cpu://*", "icmp://1.1.1.1#latency"));
        assert!(glob("*", ""));
        assert!(!glob("a*b", "acd"));
    }

    #[test]
    fn hops_truncate_at_destination() {
        let mut h = History::open(None, limits());
        for ttl in 1..=5u8 {
            h.record_hop(&HopResult {
                trace: probe(),
                at: 1,
                ttl,
                addr: Some(format!("10.0.0.{ttl}").parse().unwrap()),
                rtt_ms: (ttl != 2).then_some(ttl as f32),
                reached: false,
            });
        }
        h.record_hop(&HopResult {
            trace: probe(),
            at: 2,
            ttl: 3,
            addr: None,
            rtt_ms: Some(3.0),
            reached: true,
        });
        let hops = h.hops(&probe());
        assert_eq!(hops.len(), 3);
        assert_eq!(hops[1].loss, 1.0);
        assert_eq!(hops[2].addr, Some("10.0.0.3".parse().unwrap()));
    }
}
