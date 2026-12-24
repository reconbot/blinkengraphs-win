//! The Monitor: samples the system through [`Sensors`], runs the Prober, records both into
//! History and keeps the Verdict current. Surfaces read [`Shared`] and send [`Command`]s.

use collect::AdapterChoice;
use config::Config;
use history::History;
use model::{Metric, Probe, ProcessRow, Role, Sample, Scheme};
use probe::{Event, HttpGet, ProbeGroup, Prober};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    },
    thread,
    time::{Duration, Instant},
};
use verdict::Finding;

mod sensors;
pub use sensors::{Network, Sensors, SystemSensors};

/// Faster than this starves the UI thread for no visible gain.
const MIN_INTERVAL_MS: u64 = 250;

pub struct Shared {
    pub history: History,
    /// Most severe first; empty while Diagnostics is off.
    pub findings: Vec<Finding>,
    /// Each rule as the Verdict checked it, for the Panel's breakdown.
    pub walk: Vec<verdict::Step>,
    /// Diagnostics is off: there is no Verdict (spec `rules/probe-group.md`, Off).
    pub diagnostics_off: bool,
    pub processes: Vec<ProcessRow>,
    pub adapters: Vec<String>,
    /// The Links up now; Probes go out on the followed one (ADR 0034).
    pub links: Vec<model::Link>,
    /// The Public Address, IPv4 then IPv6 (spec `rules/public-address.md`).
    pub public: Option<[probe::public::Reading; 2]>,
    pub paused: bool,
    /// The newest Episodes, newest first (spec `rules/episodes.md`).
    pub episodes: Vec<verdict::Episode>,
    /// Bumped on every new Sample so Surfaces redraw once per Sample.
    pub sample_count: u64,
}

pub enum Command {
    Reconfigure(Box<Config>),
    /// Process rows are collected only while the Panel is open (ADR 0003).
    PanelOpen(bool),
    /// Save what a restart would lose, reply on the channel, then stop.
    Shutdown(Sender<()>),
    /// The machine is about to sleep, at this Unix time: a Pause begins.
    Suspend(f64),
    /// The machine woke at this Unix time: measuring resumes, and the Pause ends a settle time later.
    Resume(f64),
    /// Forget all recorded history; recording goes on.
    ClearHistory,
    /// Look up the Public Address again now; the user asked.
    RefreshPublic,
}

pub struct Engine {
    pub shared: Arc<Mutex<Shared>>,
    commands: Sender<Command>,
}

/// True while sampling should pause (session locked, display off, screen saver).
pub type IdleCheck = Box<dyn Fn() -> bool + Send>;

impl Engine {
    /// `at_sign_in`: Windows started the app at sign-in, so it waits the Wake Delay first.
    pub fn start(
        config: Config,
        db: Option<PathBuf>,
        at_sign_in: bool,
        wake: impl Fn() + Send + 'static,
        idle: IdleCheck,
    ) -> Self {
        let sensors = SystemSensors::new(adapter(&config), public_every(&config));
        Self::start_with(config, db, at_sign_in, sensors, wake, idle)
    }

    pub fn start_with(
        config: Config,
        db: Option<PathBuf>,
        at_sign_in: bool,
        sensors: impl Sensors + 'static,
        wake: impl Fn() + Send + 'static,
        idle: IdleCheck,
    ) -> Self {
        let launch = model::now_f64();
        let limits = config.history_limits();
        let wait_until = at_sign_in.then_some(launch + limits.wake_delay_s);
        let history = History::open_at(db.as_deref(), limits, launch, at_sign_in);
        let shared = Arc::new(Mutex::new(Shared {
            history,
            findings: vec![],
            walk: vec![],
            diagnostics_off: false,
            processes: vec![],
            adapters: vec![],
            links: vec![],
            public: None,
            paused: false,
            episodes: vec![],
            sample_count: 0,
        }));
        let (tx, rx) = channel();
        let s = shared.clone();
        thread::Builder::new()
            .name("engine".into())
            .spawn(move || {
                let mut m = Monitor::new(config, s, sensors, idle, wait_until);
                run(&mut m, rx, wake)
            })
            .expect("spawn engine");
        Self {
            shared,
            commands: tx,
        }
    }

    pub fn send(&self, c: Command) {
        let _ = self.commands.send(c);
    }

    /// A handle for threads that send commands themselves, such as power notifications.
    pub fn commands(&self) -> Sender<Command> {
        self.commands.clone()
    }

    /// Waits up to `timeout` for the engine to save history; a stuck engine must not block Quit.
    pub fn shutdown(&self, timeout: Duration) -> bool {
        let (tx, rx) = channel();
        self.send(Command::Shutdown(tx));
        rx.recv_timeout(timeout).is_ok()
    }
}

/// The network Probes that run, bucketed into Prober groups by interval, timeout and Link.
/// A Probe without `via` goes out on the default-route Link (ADR 0034); one whose `via` names
/// an adapter that isn't up sends nothing. Local and `public` Probes are the Sensors'.
pub fn groups_on(c: &Config, links: &[model::Link]) -> Vec<ProbeGroup> {
    let default = links
        .iter()
        .find(|l| l.default_route)
        .or_else(|| links.first());
    let mut gs: Vec<ProbeGroup> = Vec::new();
    for s in c.scheduled() {
        if s.probe.is_local() || s.probe.scheme == Scheme::Public {
            continue;
        }
        let link = match &s.probe.via {
            Some(alias) => match links.iter().find(|l| &l.alias == alias) {
                Some(l) => Some(l),
                None => continue,
            },
            None => default,
        };
        let interval = s.interval.max(Duration::from_millis(MIN_INTERVAL_MS));
        let id = link.map(|l| &l.id);
        match gs.iter_mut().find(|g| {
            g.interval == interval && g.timeout == s.timeout && g.link.as_ref().map(|l| &l.id) == id
        }) {
            Some(g) => g.probes.push(s.probe),
            None => gs.push(ProbeGroup {
                name: format!(
                    "every {} ms{}",
                    interval.as_millis(),
                    link.map(|l| format!(" on {}", l.alias)).unwrap_or_default()
                ),
                interval,
                timeout: s.timeout,
                probes: vec![s.probe],
                link: link.cloned(),
            }),
        }
    }
    gs
}

/// The Followed Adapter's Link: the one Diagnostics' `via` pins, else the one carrying the
/// default route (spec `rules/probe-group.md`, `via`).
fn followed_link<'a>(c: &Config, links: &'a [model::Link]) -> Option<&'a model::Link> {
    match c.diagnostics.via() {
        Some(alias) => links.iter().find(|l| l.alias == alias),
        None => links
            .iter()
            .find(|l| l.default_route)
            .or_else(|| links.first()),
    }
}

/// Each Link by the alias a Probe's `via` names it with.
fn by_alias(links: &[model::Link]) -> HashMap<String, model::LinkId> {
    links
        .iter()
        .map(|l| (l.alias.clone(), l.id.clone()))
        .collect()
}

/// The followed Link's id.
pub fn followed(c: &Config, links: &[model::Link]) -> Option<model::LinkId> {
    followed_link(c, links).map(|l| l.id.clone())
}

/// The adapter Diagnostics pins, when it isn't up.
pub fn via_missing(c: &Config, links: &[model::Link]) -> Option<String> {
    let alias = c.diagnostics.via()?;
    (!links.iter().any(|l| l.alias == alias)).then(|| alias.to_string())
}

fn adapter(c: &Config) -> AdapterChoice {
    match c.diagnostics.via() {
        None => AdapterChoice::FollowDefaultRoute,
        Some(a) => AdapterChoice::Pinned(a.to_string()),
    }
}

/// How often each Public Address lookup runs: the `public` members' intervals, or `None` for
/// a family whose member is off.
fn public_every(c: &Config) -> [Option<Duration>; 2] {
    let of = |role| {
        c.scheduled()
            .into_iter()
            .find(|s| s.role == Some(role))
            .map(|s| s.interval)
    };
    [of(Role::PublicIp4), of(Role::PublicIp6)]
}

/// Time between Samples: the shortest interval among the local Probes that run.
fn sample_every(c: &Config) -> Duration {
    c.scheduled()
        .into_iter()
        .filter(|s| s.probe.is_local())
        .map(|s| s.interval)
        .min()
        .unwrap_or(Duration::from_secs(1))
        .max(Duration::from_millis(MIN_INTERVAL_MS))
}

/// From `wall` to the next whole multiple of `every`. A Sample is filed under its whole second,
/// so each is due on the second: one due `every` after the last drifts late by the timer's lag,
/// and on Windows' 15.6 ms timer files no Sample under a second about once a minute, a gap in
/// every Metric's graph.
fn until_next(wall: f64, every: Duration) -> Duration {
    let e = every.as_secs_f64();
    Duration::from_secs_f64(e - wall.rem_euclid(e))
}

/// Each running Probe's interval, which sets its stats window (spec `rules/probe-stats.md`).
fn intervals(c: &Config) -> HashMap<Probe, f64> {
    c.scheduled()
        .into_iter()
        .map(|s| (s.probe, s.interval.as_secs_f64()))
        .collect()
}

/// The Captive-portal member's Probe as it runs.
fn captive_probe(c: &Config) -> Probe {
    let d = &c.diagnostics;
    d.member(Role::CaptivePortal)
        .row
        .url
        .clone()
        .with_via(d.via())
}

/// What the Verdict reads besides History (spec `rules/verdict.md`, Input).
pub struct Seen<'a> {
    pub net: &'a Network,
    pub links: &'a [model::Link],
    /// The Captive-portal member's last successful GET.
    pub captive: Option<HttpGet>,
}

/// The Verdict for what History holds at `now`, reading Diagnostics' members by role; `None`
/// while Diagnostics is off (spec `rules/probe-group.md`, Off).
pub fn diagnose(h: &History, c: &Config, seen: &Seen, now: u64) -> Option<verdict::Verdict> {
    let d = &c.diagnostics;
    if !d.enabled {
        return None;
    }
    let (members, tunnel) = verdict_members(h, c, seen.links, now);
    let on = |role: Role| d.member(role).row.enabled();
    let sample = h.last_sample();
    let local = verdict::Local {
        cpu_busy: sample
            .filter(|_| on(Role::Cpu))
            .map(|s| s.get(Metric::CpuBusy)),
        memory: sample
            .filter(|_| on(Role::Memory))
            .map(|s| (s.pressure, s.get(Metric::MemPageIns))),
        disks: sample.filter(|_| on(Role::Disk)).map(|s| s.disks.clone()),
        net_up: sample
            .filter(|_| on(Role::Net))
            .map(|s| s.get(Metric::NetUp)),
    };
    let peak = h
        .recent(&history::Key::Metric(Metric::NetUp), usize::MAX)
        .into_iter()
        .flatten()
        .fold(0.0f32, f32::max) as f64;
    Some(verdict::explain(&verdict::Input {
        members: &members,
        local,
        captive: seen
            .captive
            .filter(|_| on(Role::CaptivePortal))
            .map(|g| verdict::Captive {
                http_status: g.status,
                body_bytes: g.body_bytes,
            }),
        upload_peak_bps: peak,
        via_vpn: seen.net.via_vpn || tunnel,
        captive_portal: seen.net.captive_portal,
    }))
}

/// The Offline headline, when there is no path or no adapter Diagnostics' `via` names.
fn offline(c: &Config, net: &Network, links: &[model::Link]) -> Option<String> {
    if !net.path_up {
        return Some("No network connection".into());
    }
    via_missing(c, links).map(|a| format!("{a} not connected"))
}

/// Whether a Gateway or Internet member with stats has a Round started at or after `from`, or
/// none of them is on (spec `rules/verdict-state.md`, Input).
fn evidence(h: &History, c: &Config, links: &[model::Link], from: f64, now: u64) -> bool {
    let judges = |r: Role| r == Role::Gateway || r.is_internet();
    if !c
        .diagnostics
        .members
        .iter()
        .any(|m| judges(m.role) && m.row.enabled())
    {
        return true;
    }
    let (members, tunnel) = verdict_members(h, c, links, now);
    // Set back, the wall clock would put every new Round before `from`.
    let from = if from > now as f64 + 1.0 { 0.0 } else { from };
    members.iter().filter(|m| judges(m.role)).any(|m| {
        let link = match carrier(links) {
            Some(c) if tunnel && m.role == Role::Gateway => Some(c),
            _ => h.followed(),
        };
        h.newest_on(link, &m.probe)
            .is_some_and(|at| at as f64 >= from)
    })
}

/// The Link that carries a tunnel: the first active one that is not a tunnel itself.
fn carrier(links: &[model::Link]) -> Option<&model::LinkId> {
    links
        .iter()
        .find(|l| l.kind != model::LinkKind::Vpn)
        .map(|l| &l.id)
}

/// The network members with stats on the followed Link, in role order, and whether that Link
/// is a VPN tunnel. A tunnel has no Gateway of its own, so the Gateway member's stats are
/// those of the Link carrying it: the first active Link that is not a tunnel (spec
/// `rules/verdict.md`, Input).
pub fn verdict_members(
    h: &History,
    c: &Config,
    links: &[model::Link],
    now: u64,
) -> (Vec<verdict::Member>, bool) {
    let tunnel = h
        .followed()
        .and_then(|f| links.iter().find(|l| &l.id == f))
        .is_some_and(|l| l.kind == model::LinkKind::Vpn);
    let carrier = carrier(links).filter(|_| tunnel);
    let d = &c.diagnostics;
    let members = d
        .members
        .iter()
        .filter(|m| m.row.enabled() && !m.row.url.is_local())
        .filter_map(|m| {
            let probe = m.row.url.clone().with_via(d.via());
            let stat = match carrier {
                Some(c) if m.role == Role::Gateway => h.now_on(Some(c), &probe, now),
                _ => h.now(&probe, now),
            }?;
            Some(verdict::Member {
                role: m.role,
                probe,
                stat,
            })
        })
        .collect();
    (members, tunnel)
}

fn run<S: Sensors>(m: &mut Monitor<S>, commands: Receiver<Command>, wake: impl Fn()) {
    loop {
        let timeout = m
            .next_sample
            .saturating_duration_since(Instant::now())
            // Past the second, not on it: the wall clock is read a moment after the Instant
            // that set the due time.
            .saturating_add(Duration::from_millis(2))
            .min(Duration::from_millis(250));
        match commands.recv_timeout(timeout) {
            Ok(Command::Shutdown(done)) => {
                let mut s = m.shared.lock().unwrap();
                // Not measuring from here to the next launch: a Pause.
                s.history.begin_pause(model::now_f64());
                s.history.close(model::now());
                drop(s);
                let _ = done.send(());
                return;
            }
            Ok(c) => m.command(c),
            Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {}
        }
        if m.tick(Instant::now(), model::now_f64()) {
            wake();
        }
    }
}

struct Monitor<S> {
    config: Config,
    shared: Arc<Mutex<Shared>>,
    sensors: S,
    prober: Prober,
    events: Receiver<Event>,
    idle: IdleCheck,
    panel_open: bool,
    /// Resting while idle (display off, locked, screen saver).
    resting: bool,
    /// Between a suspend and the resume.
    suspended: bool,
    /// The last reading of `Sensors::slept_s`, and when it was taken.
    slept: Option<(f64, f64)>,
    settle_s: f64,
    wake_delay_s: f64,
    /// When the running Wake Delay ends: nothing is measured until then.
    delayed_until: Option<f64>,
    /// Per Link, the stretches after it appeared or changed that cut its own Rounds.
    settles: HashMap<model::LinkId, Vec<history::pause::Pause>>,
    /// The Captive-portal member's last successful GET.
    captive: Option<HttpGet>,
    /// The Verdict's state, and Settling inside it (spec `rules/verdict-state.md`).
    machine: verdict::Machine<Option<model::LinkId>>,
    /// When the path or the `via` adapter last came back, or the followed Link changed: a Round
    /// from before says nothing about the network now.
    network_since: f64,
    was_offline: bool,
    was_followed: Option<model::LinkId>,
    /// Each rule's stretch in the settled Verdict, kept as recent events.
    episodes: verdict::Episodes,
    timing: verdict::Timing,
    /// Settling's clock starts here: it only moves forward, so a wall-clock change can't
    /// stretch or cut a hold.
    epoch: Instant,
    next_sample: Instant,
    next_procs: Instant,
    next_adapters: Instant,
}

/// The Episodes a list shows: the newest few.
const EPISODES_SHOWN: usize = 20;

/// Saves the Episodes at `changed` with History's next Raw write, drops those A3 no longer
/// keeps, and shows the newest.
fn save_episodes(e: &verdict::Episodes, changed: &[usize], s: &mut Shared) {
    for &i in changed {
        let ep = &e.list[i];
        if let (Ok(body), Ok(rule)) = (serde_json::to_string(ep), serde_json::to_value(ep.rule)) {
            let rule = rule.as_str().unwrap_or_default().to_string();
            s.history.save_episode(&rule, ep.start, ep.end, body);
        }
    }
    if !changed.is_empty() {
        publish(e, s);
    }
}

fn publish(e: &verdict::Episodes, s: &mut Shared) {
    s.episodes = e.newest(EPISODES_SHOWN);
}

/// A just-joined Ethernet or Wi-Fi Gateway whose MAC isn't read yet would record under an
/// identity that lasts only until it is, so it waits up to this long for the MAC; the identity
/// with the MAC then settles as usual. Other kinds, such as a VPN, have no neighbor entry.
const MAC_WAIT_S: f64 = 30.0;

fn settle_s(l: &model::Link, settle_s: f64) -> f64 {
    let waits = l.id.gateway.is_some()
        && l.id.gateway_mac.is_none()
        && matches!(l.kind, model::LinkKind::Ethernet | model::LinkKind::WiFi);
    if waits { MAC_WAIT_S } else { settle_s }
}

impl<S: Sensors> Monitor<S> {
    /// `wait_until`: the end of a launch's Wake Delay, when it launched at sign-in.
    fn new(
        config: Config,
        shared: Arc<Mutex<Shared>>,
        mut sensors: S,
        idle: IdleCheck,
        wait_until: Option<f64>,
    ) -> Self {
        // Links first, so the first Rounds already go out on them.
        let links = sensors.links();
        sensors.set_links(links.iter().map(|l| l.id.luid).collect());
        let (prober, events) = Prober::start(groups_on(&config, &links), config.probe_limits());
        prober.set_paused(wait_until.is_some());
        {
            let mut s = shared.lock().unwrap();
            s.paused = wait_until.is_some();
            let f = followed(&config, &links);
            s.history.set_followed(f, model::now());
            s.history.set_adapters(by_alias(&links));
            s.history.set_intervals(intervals(&config));
            s.links = links;
        }
        let episodes = {
            let mut s = shared.lock().unwrap();
            let stored = s
                .history
                .stored_episodes()
                .iter()
                .filter_map(|b| serde_json::from_str(b).ok())
                .collect();
            let mut e = verdict::Episodes::restore(stored);
            e.retain(s.history.episode_floor());
            publish(&e, &mut s);
            e
        };
        let now = Instant::now();
        let mut monitor = Self {
            config,
            shared,
            sensors,
            prober,
            events,
            idle,
            panel_open: false,
            resting: false,
            suspended: false,
            slept: None,
            settle_s: config::defaults::get().history.settle_s,
            wake_delay_s: config::defaults::get().history.wake_delay_s,
            delayed_until: wait_until,
            settles: HashMap::new(),
            captive: None,
            machine: verdict::Machine::default(),
            network_since: 0.0,
            was_offline: false,
            was_followed: None,
            episodes,
            timing: {
                let v = config::defaults::get().verdict;
                verdict::Timing {
                    sustain_s: v.sustain_s,
                    hold_s: v.hold_s,
                }
            },
            epoch: now,
            next_sample: now,
            next_procs: now,
            next_adapters: now,
        };
        let shared = monitor.shared.clone();
        monitor.pause_verdict(&mut shared.lock().unwrap());
        monitor
    }

    fn command(&mut self, c: Command) {
        match c {
            Command::Reconfigure(c) => {
                self.sensors.set_adapter(adapter(&c));
                self.sensors.set_public_every(public_every(&c));
                let mut s = self.shared.lock().unwrap();
                s.history.set_intervals(intervals(&c));
                self.prober.reconfigure(groups_on(&c, &s.links));
                s.history.set_archive_days(c.history.archive_days);
                let f = followed(&c, &s.links);
                s.history.set_followed(f, model::now());
                drop(s);
                self.config = *c;
            }
            Command::PanelOpen(open) => self.panel_open = open,
            Command::Shutdown(_) => {}
            Command::ClearHistory => {
                let mut s = self.shared.lock().unwrap();
                s.history.clear();
                self.episodes = verdict::Episodes::default();
                publish(&self.episodes, &mut s);
            }
            Command::RefreshPublic => self.sensors.refresh_public(),
            Command::Suspend(at) => {
                // Also while resting or in a Wake Delay: a launch's delay has already closed
                // its Pause, so the sleep needs one of its own.
                self.stop(at);
                self.suspended = true;
                self.delayed_until = None;
            }
            Command::Resume(at) => {
                // The time asleep is this Pause's, not a missed one. A resume with no suspend
                // before it (a critical one) keeps the reading, so the next tick finds the sleep
                // and waits the Wake Delay from there.
                if self.suspended {
                    self.slept = None;
                    self.suspended = false;
                    self.delayed_until = Some(at + self.wake_delay_s);
                }
            }
        }
    }

    fn measuring(&self) -> bool {
        !self.resting && !self.suspended && self.delayed_until.is_none()
    }

    /// Measuring stops at `at`: a Pause begins and the Prober rests.
    fn stop(&mut self, at: f64) {
        self.prober.set_paused(true);
        let shared = self.shared.clone();
        let mut s = shared.lock().unwrap();
        self.pause_verdict(&mut s);
        let closed = self.episodes.pause();
        save_episodes(&self.episodes, &closed, &mut s);
        s.history.begin_pause(at);
        s.paused = true;
    }

    /// Shows the Verdict as Paused: at a launch, and as soon as measuring stops, since no tick
    /// judges until it resumes.
    fn pause_verdict(&mut self, s: &mut Shared) {
        let run = verdict::Run {
            diagnostics_on: self.config.diagnostics.enabled,
            paused: true,
            offline: None,
            link: None,
            evidence: false,
            firing: &[],
        };
        let at = self.epoch.elapsed().as_secs_f64();
        s.findings = self.machine.run(at, run, self.timing);
        s.walk = verdict::Verdict::default().walk_in(self.machine.state(), false);
    }

    /// Measuring resumes at `at`; the Pause lasts `pause_s` more (spec `rules/history.md`,
    /// Pauses).
    fn start(&mut self, at: f64, pause_s: f64) {
        self.prober.set_paused(false);
        let mut s = self.shared.lock().unwrap();
        s.history.end_pause(at + pause_s);
        s.paused = false;
    }

    /// Records a Round's results, unless a Pause cut it.
    fn round(&mut self, r: probe::Round) {
        let mut s = self.shared.lock().unwrap();
        if s.history.cut(r.start, r.end) {
            return;
        }
        if let Some(settles) = r.link.as_ref().and_then(|l| self.settles.get(l))
            && history::pause::cut(r.start, r.end, settles)
        {
            return;
        }
        // A Round sent with no Link went where the OS routed it: the default-route Link. With
        // none, such as while a network is being joined, it is not recorded: a line of results
        // under no network is only noise in the Panel.
        let Some(link) = r.link.or_else(|| {
            s.links
                .iter()
                .find(|l| l.default_route)
                .map(|l| l.id.clone())
        }) else {
            return;
        };
        let link = Some(link);
        s.history.record_round(link.as_ref(), &r.probes, &r.hops);
        for p in &r.denied {
            s.history.record_denied(link.as_ref(), p, r.at);
        }
        let cp = captive_probe(&self.config);
        if let Some((_, g)) = r.http.iter().rev().find(|(p, _)| *p == cp) {
            self.captive = Some(*g);
        }
    }

    /// Takes up the Links up now: History follows the Followed Adapter's, and the Probe Groups
    /// move when a Link they run on changes.
    fn update_links(&mut self, links: Vec<model::Link>, wall: f64) {
        let mut s = self.shared.lock().unwrap();
        if links != s.links {
            // Another network may give the same address another name, as `ping` assumes too.
            probe::names::forget();
            // A Link that appeared, or whose Gateway or IP versions changed, waits the
            // settle time (spec `rules/history.md`, Link settle); the others go on.
            for l in links.iter().filter(|l| !s.links.contains(l)) {
                let settle = history::pause::link_settle(&[wall], settle_s(l, self.settle_s));
                self.settles.entry(l.id.clone()).or_default().extend(settle);
            }
            self.settles
                .retain(|id, _| links.iter().any(|l| &l.id == id));
            for v in self.settles.values_mut() {
                v.retain(|p| p.end > wall - 60.0);
            }
            // A Probe set to an adapter moves with it, whichever Link is followed.
            let groups = groups_on(&self.config, &links);
            if groups != groups_on(&self.config, &s.links) {
                self.prober.reconfigure(groups);
            }
            self.sensors
                .set_links(links.iter().map(|l| l.id.luid).collect());
            // The way out may have changed (spec `rules/public-address.md`, Refresh).
            self.sensors.refresh_public();
            s.history.set_adapters(by_alias(&links));
            s.links = links;
        }
        let f = followed(&self.config, &s.links);
        s.history.set_followed(f, wall as u64);
    }

    /// A suspend Windows never announced, such as a critical one, shows as time asleep that
    /// grew since the last tick, or as a wall-clock gap between ticks that come every 250 ms
    /// at most; that stretch becomes a Pause after the fact. The gap catches Modern Standby,
    /// where the unbiased clock keeps running and a minute asleep reads as about 2 s
    /// (research 08 §5). A hang that long also becomes a Pause, which is as true.
    fn catch_missed_sleep(&mut self, wall: f64) {
        let slept = self.sensors.slept_s();
        if let Some((before, last)) = self.slept
            && (slept - before > 1.0 || wall - last >= 2.0)
            && self.measuring()
        {
            self.stop(last);
            self.delayed_until = Some(wall + self.wake_delay_s);
        }
        self.slept = Some((slept, wall));
    }

    /// When the Wake Delay ends, measuring resumes and the Pause ends with it, or, resting by
    /// then, the Pause runs on until the rest ends.
    fn end_wake_delay(&mut self, wall: f64) {
        let Some(until) = self.delayed_until.filter(|&t| wall >= t) else {
            return;
        };
        self.delayed_until = None;
        if self.measuring() {
            self.start(until, 0.0);
        } else {
            self.stop(until);
        }
    }

    /// Records Probe results, then, when a Sample is due, takes it and updates the Verdict.
    /// True when Surfaces should redraw.
    fn tick(&mut self, now: Instant, wall: f64) -> bool {
        let at = wall as u64;
        self.catch_missed_sleep(wall);
        self.end_wake_delay(wall);
        let events: Vec<Event> = self.events.try_iter().collect();
        for e in events {
            if let Event::Round(r) = e {
                self.round(r);
            }
        }
        if now < self.next_sample {
            return false;
        }
        let every = |ms: u64| Duration::from_millis(ms.max(MIN_INTERVAL_MS));
        self.next_sample = now + until_next(wall, sample_every(&self.config));

        let rest = self.config.pause_when_idle && (self.idle)();
        if rest != self.resting {
            let was = self.measuring();
            self.resting = rest;
            match (was, self.measuring()) {
                (true, false) => self.stop(wall),
                (false, true) => self.start(wall, self.settle_s),
                _ => {}
            }
        }
        if !self.measuring() {
            return false;
        }
        // Measuring goes on even when nothing gets recorded, as while Offline.
        self.shared.lock().unwrap().history.alive(at);
        let Some(mut sample): Option<Sample> = self.sensors.sample() else {
            return false;
        };
        sample.at = at;
        let procs = (self.panel_open && now >= self.next_procs).then(|| {
            self.next_procs = now + every(self.config.process_interval_ms);
            self.sensors.processes(10)
        });
        let adapters = (now >= self.next_adapters).then(|| {
            self.next_adapters = now + Duration::from_secs(10);
            let links = self.sensors.links();
            self.update_links(links, wall);
            self.sensors.adapters()
        });
        let net = self.sensors.network();

        let mut s = self.shared.lock().unwrap();
        s.history.record_sample(&sample);
        for r in &sample.link_rates {
            if let Some(l) = s
                .links
                .iter()
                .find(|l| l.id.luid == r.luid)
                .map(|l| l.id.clone())
            {
                s.history.record_link_rate(&l, at, r.down, r.up);
            }
        }
        if let Some(p) = procs {
            s.processes = p;
        }
        if let Some(a) = adapters {
            s.adapters = a;
            s.public = self.sensors.public_address();
        }
        let public = self.sensors.public_results();
        if !public.is_empty() {
            let link = s.history.followed().cloned();
            let via = self.config.diagnostics.via();
            let results: Vec<model::ProbeResult> = public
                .into_iter()
                .map(|mut r| {
                    r.probe = r.probe.with_via(via);
                    r
                })
                .collect();
            s.history.record_round(link.as_ref(), &results, &[]);
        }
        let seen = Seen {
            net: &net,
            links: &s.links,
            captive: self.captive,
        };
        let v = diagnose(&s.history, &self.config, &seen, at);
        let offline = offline(&self.config, &net, &s.links);
        let link = s.history.followed().cloned();
        if (self.was_offline && offline.is_none()) || self.was_followed != link {
            self.network_since = wall;
        }
        self.was_offline = offline.is_some();
        self.was_followed = link.clone();
        let resumed = s.history.pause_end().unwrap_or(0.0);
        let from = resumed.max(self.network_since);
        let evidence = net.captive_portal || evidence(&s.history, &self.config, &s.links, from, at);
        s.diagnostics_off = v.is_none();
        let v = v.unwrap_or_default();
        let firing: Vec<_> = v
            .findings
            .iter()
            .filter(|f| f.rule.is_some())
            .cloned()
            .collect();
        let run = verdict::Run {
            diagnostics_on: !s.diagnostics_off,
            paused: wall < resumed,
            offline,
            link,
            evidence,
            firing: &firing,
        };
        let clock = now.saturating_duration_since(self.epoch).as_secs_f64();
        s.findings = self.machine.run(clock, run, self.timing);
        s.walk = v.walk_in(self.machine.state(), evidence);
        self.episodes.retain(s.history.episode_floor());
        let changed = if matches!(
            self.machine.state(),
            verdict::State::Off | verdict::State::Paused
        ) {
            self.episodes.pause()
        } else {
            let link = s.history.followed().cloned();
            self.episodes.observe(at, &s.findings, link.as_ref())
        };
        save_episodes(&self.episodes, &changed, &mut s);
        s.sample_count += 1;
        true
    }
}

#[cfg(test)]
mod tests;
