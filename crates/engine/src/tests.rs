use super::*;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use verdict::FaultDomain;

/// Scripted Sensors: a fixed Sample and network state; counts process reads.
#[derive(Clone, Default)]
struct Fake {
    net: Network,
    process_reads: Arc<AtomicUsize>,
    slept: Arc<Mutex<f64>>,
    links: Arc<Mutex<Vec<model::Link>>>,
    link_rates: Vec<model::LinkRate>,
    watched_links: Arc<Mutex<Vec<u64>>>,
    public: Option<[probe::public::Reading; 2]>,
    public_refreshes: Arc<AtomicUsize>,
}

impl Sensors for Fake {
    fn sample(&mut self) -> Option<Sample> {
        let mut s = Sample {
            link_rates: self.link_rates.clone(),
            ..Sample::default()
        };
        s.set(Metric::CpuBusy, 0.2);
        Some(s)
    }
    fn processes(&mut self, _: usize) -> Vec<ProcessRow> {
        self.process_reads.fetch_add(1, Ordering::Relaxed);
        vec![]
    }
    fn adapters(&mut self) -> Vec<String> {
        vec!["Ethernet".into()]
    }
    fn set_adapter(&mut self, _: AdapterChoice) {}
    fn network(&mut self) -> Network {
        self.net
    }
    fn slept_s(&mut self) -> f64 {
        *self.slept.lock().unwrap()
    }
    fn links(&mut self) -> Vec<model::Link> {
        self.links.lock().unwrap().clone()
    }
    fn public_address(&mut self) -> Option<[probe::public::Reading; 2]> {
        self.public.clone()
    }
    fn set_links(&mut self, luids: Vec<u64>) {
        *self.watched_links.lock().unwrap() = luids;
    }
    fn refresh_public(&mut self) {
        self.public_refreshes.fetch_add(1, Ordering::Relaxed);
    }
    fn set_public_every(&mut self, _: [Option<Duration>; 2]) {}
    fn public_results(&mut self) -> Vec<model::ProbeResult> {
        vec![]
    }
}

const AT: u64 = 1_800_000_000;
const WALL: f64 = AT as f64;

fn monitor(fake: Fake, idle: bool) -> Monitor<Fake> {
    let idle = Arc::new(AtomicBool::new(idle));
    monitor_with(fake, Box::new(move || idle.load(Ordering::Relaxed)))
}

fn monitor_with(fake: Fake, idle: IdleCheck) -> Monitor<Fake> {
    monitor_launched(fake, idle, None)
}

fn monitor_launched(fake: Fake, idle: IdleCheck, wait_until: Option<f64>) -> Monitor<Fake> {
    let config = Config::default();
    let shared = Arc::new(Mutex::new(Shared {
        // Launched at 0, so the first-launch Pause sits far before the tests' WALL.
        history: History::open_at(None, config.history_limits(), 0.0, false),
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
    Monitor::new(config, shared, fake, idle, wait_until)
}

fn domains(m: &Monitor<Fake>) -> Vec<FaultDomain> {
    m.shared
        .lock()
        .unwrap()
        .findings
        .iter()
        .map(|f| f.domain)
        .collect()
}

#[test]
fn a_due_sample_is_recorded_and_judged() {
    let mut m = monitor(Fake::default(), false);
    let t0 = Instant::now();
    assert!(m.tick(t0, WALL));
    let s = m.shared.lock().unwrap();
    assert_eq!(s.sample_count, 1);
    assert_eq!(s.history.last_sample().unwrap().at, AT);
    assert_eq!(s.adapters, ["Ethernet"]);
    assert!(!s.findings.is_empty());
}

#[test]
fn nothing_happens_before_the_next_sample_is_due() {
    let mut m = monitor(Fake::default(), false);
    let t0 = Instant::now();
    assert!(m.tick(t0, WALL));
    assert!(!m.tick(t0 + Duration::from_millis(10), WALL));
    assert_eq!(m.shared.lock().unwrap().sample_count, 1);
}

#[test]
fn a_late_timer_still_files_a_sample_under_every_second() {
    let mut m = monitor(Fake::default(), false);
    let t0 = Instant::now();
    m.tick(t0, WALL);
    // Windows' default timer wakes up to 15.6 ms late.
    let late = Duration::from_millis(16);
    for _ in 0..120 {
        let t = m.next_sample + late;
        m.tick(t, WALL + (t - t0).as_secs_f64());
    }
    let s = m.shared.lock().unwrap();
    let cpu = history::Key::Metric(Metric::CpuBusy);
    assert!(
        s.history
            .by_second(&cpu, AT + 120, 121)
            .iter()
            .all(Option::is_some)
    );
}

#[test]
fn processes_are_read_only_while_the_panel_is_open() {
    let fake = Fake::default();
    let reads = fake.process_reads.clone();
    let mut m = monitor(fake, false);
    let t0 = Instant::now();
    m.tick(t0, WALL);
    assert_eq!(reads.load(Ordering::Relaxed), 0);
    m.command(Command::PanelOpen(true));
    ticks(&mut m, t0, 1..=1);
    assert_eq!(reads.load(Ordering::Relaxed), 1);
}

#[test]
fn idle_pauses_sampling() {
    let mut m = monitor(Fake::default(), true);
    assert!(!m.tick(Instant::now(), WALL));
    let s = m.shared.lock().unwrap();
    assert!(s.paused);
    assert_eq!(s.sample_count, 0);
}

#[test]
fn network_facts_reach_the_verdict() {
    let offline = Fake {
        net: Network {
            path_up: false,
            ..Network::default()
        },
        ..Fake::default()
    };
    let mut m = monitor(offline, false);
    m.tick(Instant::now(), WALL);
    assert!(domains(&m).contains(&FaultDomain::Offline));

    let portal = Fake {
        net: Network {
            captive_portal: true,
            ..Network::default()
        },
        ..Fake::default()
    };
    let mut m = monitor(portal, false);
    m.tick(Instant::now(), WALL);
    assert!(domains(&m).contains(&FaultDomain::CaptivePortal));
}

#[test]
fn an_offline_stretch_is_an_episode_that_a_pause_closes() {
    let offline = Fake {
        net: Network {
            path_up: false,
            ..Network::default()
        },
        ..Fake::default()
    };
    let mut m = monitor(offline, false);
    m.tick(Instant::now(), WALL);
    let open = m.shared.lock().unwrap().episodes.clone();
    assert_eq!(open.len(), 1);
    assert_eq!((open[0].rule, open[0].open), (verdict::Rule::Offline, true));
    m.command(Command::Suspend(WALL + 1.0));
    let closed = m.shared.lock().unwrap().episodes.clone();
    assert!(!closed[0].open, "a Pause ends it");
}

/// The Pauses the test made: all but the first launch's.
fn pauses(m: &Monitor<Fake>) -> Vec<history::pause::Pause> {
    let p = m.shared.lock().unwrap().history.pauses();
    p.into_iter().filter(|p| p.begin > 1.0).collect()
}

fn settle() -> f64 {
    config::defaults::get().history.settle_s
}

fn wake_delay() -> f64 {
    config::defaults::get().history.wake_delay_s
}

/// Ticks once a second at each of `secs` after `t0`: further apart, a tick reads as a sleep.
fn ticks(m: &mut Monitor<Fake>, t0: Instant, secs: std::ops::RangeInclusive<u64>) {
    for i in secs {
        m.tick(t0 + Duration::from_secs(i), WALL + i as f64);
    }
}

fn sample_count(m: &Monitor<Fake>) -> u64 {
    m.shared.lock().unwrap().sample_count
}

fn round(start: f64, end: f64) -> probe::Round {
    let at = start as u64;
    probe::Round {
        at,
        start,
        end,
        link: None,
        probes: vec![model::ProbeResult {
            probe: icmp_1111(),
            at,
            rtt_ms: Some(12.0),
        }],
        hops: vec![],
        denied: vec![],
        http: vec![],
    }
}

fn icmp_1111() -> model::Probe {
    "icmp://1.1.1.1".parse().unwrap()
}

#[test]
fn idle_rest_is_a_pause_that_ends_a_settle_time_after_measuring_resumes() {
    let idle = Arc::new(AtomicBool::new(false));
    let flag = idle.clone();
    let mut m = monitor_with(
        Fake::default(),
        Box::new(move || flag.load(Ordering::Relaxed)),
    );
    let t0 = Instant::now();
    m.tick(t0, WALL);
    idle.store(true, Ordering::Relaxed);
    m.tick(t0 + Duration::from_secs(1), WALL + 1.0);
    idle.store(false, Ordering::Relaxed);
    m.tick(t0 + Duration::from_secs(60), WALL + 60.0);
    let p = pauses(&m);
    assert_eq!(p.len(), 1);
    assert_eq!((p[0].begin, p[0].end), (WALL + 1.0, WALL + 60.0 + settle()));
}

#[test]
fn suspend_and_resume_bound_a_pause() {
    let mut m = monitor(Fake::default(), false);
    let t0 = Instant::now();
    m.tick(t0, WALL);
    m.command(Command::Suspend(WALL + 0.5));
    assert!(m.shared.lock().unwrap().paused);
    m.command(Command::Resume(WALL + 3600.0));
    m.tick(t0 + Duration::from_secs(3610), WALL + 3600.0 + wake_delay());
    assert!(!m.shared.lock().unwrap().paused);
    let p = pauses(&m);
    assert_eq!(
        (p[0].begin, p[0].end),
        (WALL + 0.5, WALL + 3600.0 + wake_delay())
    );
}

#[test]
fn a_wake_measures_nothing_for_the_wake_delay() {
    let mut m = monitor(Fake::default(), false);
    let t0 = Instant::now();
    m.tick(t0, WALL);
    m.command(Command::Suspend(WALL + 0.5));
    m.command(Command::Resume(WALL + 3600.0));
    let mut t = t0;
    for i in 0..9 {
        t = t0 + Duration::from_secs(3600 + i);
        m.tick(t, WALL + 3600.0 + i as f64);
    }
    assert_eq!(sample_count(&m), 1, "sampled during the Wake Delay");
    assert!(m.prober.paused(), "probed during the Wake Delay");
    assert!(m.shared.lock().unwrap().paused);
    m.tick(
        t + Duration::from_millis(1500),
        WALL + 3600.0 + wake_delay() + 0.5,
    );
    assert_eq!(sample_count(&m), 2);
    assert!(!m.prober.paused());
    assert_eq!(
        pauses(&m)[0].end,
        WALL + 3600.0 + wake_delay(),
        "no settle time after it"
    );
}

#[test]
fn a_launch_at_sign_in_measures_nothing_for_the_wake_delay() {
    let idle = Box::new(|| false);
    let mut m = monitor_launched(Fake::default(), idle, Some(WALL + wake_delay()));
    let t0 = Instant::now();
    m.tick(t0, WALL + 1.0);
    assert_eq!(sample_count(&m), 0);
    assert!(m.prober.paused());
    assert!(m.shared.lock().unwrap().paused);
    m.tick(t0 + Duration::from_secs(10), WALL + wake_delay());
    assert_eq!(sample_count(&m), 1);
    assert!(!m.prober.paused());
}

#[test]
fn resting_when_the_wake_delay_ends_keeps_the_pause_until_the_rest_ends() {
    let idle = Arc::new(AtomicBool::new(false));
    let flag = idle.clone();
    let mut m = monitor_with(
        Fake::default(),
        Box::new(move || flag.load(Ordering::Relaxed)),
    );
    let t0 = Instant::now();
    m.tick(t0, WALL);
    m.command(Command::Suspend(WALL + 1.0));
    m.command(Command::Resume(WALL + 100.0));
    idle.store(true, Ordering::Relaxed);
    m.tick(t0 + Duration::from_secs(1), WALL + 101.0);
    m.tick(t0 + Duration::from_secs(20), WALL + 120.0);
    idle.store(false, Ordering::Relaxed);
    m.tick(t0 + Duration::from_secs(40), WALL + 140.0);
    let p = pauses(&m);
    assert_eq!(p.len(), 1);
    assert_eq!(
        (p[0].begin, p[0].end),
        (WALL + 1.0, WALL + 140.0 + settle())
    );
}

#[test]
fn a_round_a_pause_cut_records_nothing() {
    let wired = link(1, "Ethernet", true);
    let fake = Fake::default();
    *fake.links.lock().unwrap() = vec![wired.clone()];
    let mut m = monitor(fake, false);
    m.command(Command::Suspend(WALL + 0.8));
    m.round(round(WALL + 0.1, WALL + 1.1));
    m.command(Command::Resume(WALL + 10.0));
    m.tick(Instant::now(), WALL + 10.0 + wake_delay());
    m.round(round(WALL + 20.1, WALL + 20.2));
    let h = &m.shared.lock().unwrap().history;
    let key = history::Key::Probe(Some(wired.id), icmp_1111());
    assert_eq!(h.recent(&key, 10), [Some(12.0)]);
}

#[test]
fn a_round_with_no_link_records_nothing() {
    let mut m = monitor(Fake::default(), false);
    m.round(round(WALL + 0.1, WALL + 0.2));
    assert!(m.shared.lock().unwrap().history.series_keys().is_empty());
}

#[test]
fn a_gateway_waits_for_its_mac_before_it_records() {
    let fake = Fake::default();
    let links = fake.links.clone();
    let mut m = monitor(fake, false);
    let t0 = Instant::now();
    m.tick(t0, WALL);
    let mut wifi = link(2, "Wi-Fi", true);
    wifi.id.gateway_mac = None;
    links.lock().unwrap().push(wifi.clone());
    for i in 1..=10 {
        m.tick(t0 + Duration::from_secs(i), WALL + i as f64);
    }
    let after_settle = WALL + 10.0 + settle() + 1.0;
    m.round(round_on(&wifi, after_settle, after_settle + 0.1));
    let h = &m.shared.lock().unwrap().history;
    assert!(
        h.series_keys().is_empty(),
        "recorded before its MAC was read"
    );
}

#[test]
fn a_sleep_with_no_notice_is_found_and_paused() {
    let fake = Fake::default();
    let slept = fake.slept.clone();
    let mut m = monitor(fake, false);
    let t0 = Instant::now();
    m.tick(t0, WALL);
    *slept.lock().unwrap() = 600.0;
    m.tick(t0 + Duration::from_secs(1), WALL + 601.0);
    assert!(m.prober.paused(), "probed during the Wake Delay");
    m.tick(t0 + Duration::from_secs(11), WALL + 601.0 + wake_delay());
    let p = pauses(&m);
    assert_eq!(p.len(), 1);
    assert_eq!((p[0].begin, p[0].end), (WALL, WALL + 601.0 + wake_delay()));
}

#[test]
fn a_wall_clock_gap_is_a_sleep_even_when_the_sleep_clock_barely_moves() {
    // Modern Standby keeps the unbiased clock running: a minute asleep reads as about 2 s
    // (research 08 §5), so a short sleep can count under 1 s.
    let fake = Fake::default();
    let slept = fake.slept.clone();
    let mut m = monitor(fake, false);
    let t0 = Instant::now();
    m.tick(t0, WALL);
    *slept.lock().unwrap() = 0.5;
    m.tick(t0 + Duration::from_secs(1), WALL + 30.0);
    m.tick(t0 + Duration::from_secs(11), WALL + 30.0 + wake_delay());
    let p = pauses(&m);
    assert_eq!(p.len(), 1);
    assert_eq!((p[0].begin, p[0].end), (WALL, WALL + 30.0 + wake_delay()));
}

#[test]
fn ticks_a_second_apart_are_no_sleep() {
    let mut m = monitor(Fake::default(), false);
    let t0 = Instant::now();
    for i in 0..5 {
        m.tick(t0 + Duration::from_secs(i), WALL + i as f64);
    }
    assert!(pauses(&m).is_empty());
}

#[test]
fn the_verdict_says_resuming_after_a_pause() {
    let mut m = monitor(Fake::default(), false);
    let t0 = Instant::now();
    // A launch, before the first tick, is Paused too.
    assert_eq!(domains(&m), [FaultDomain::Paused]);
    m.command(Command::Suspend(WALL));
    assert_eq!(domains(&m), [FaultDomain::Paused]);
    m.command(Command::Resume(WALL + 100.0));
    // The Pause ends with the Wake Delay, and so does Resuming.
    m.tick(t0, WALL + 100.0 + wake_delay());
    assert_eq!(domains(&m), [FaultDomain::Checking]);
}

#[test]
fn all_clear_waits_for_a_result_on_this_link() {
    let fake = Fake::default();
    let wired = link(1, "Ethernet", true);
    *fake.links.lock().unwrap() = vec![wired.clone()];
    let links = fake.links.clone();
    let mut m = monitor(fake, false);
    let t0 = Instant::now();
    let second = |m: &mut Monitor<Fake>, i: u64| {
        m.tick(t0 + Duration::from_secs(i), WALL + i as f64);
        domains(m)
    };
    // However long nothing answers or fails.
    for i in 0..60 {
        assert_eq!(second(&mut m, i), [FaultDomain::Checking], "at {i}");
    }
    second(&mut m, 60);
    m.round(round_on(&wired, WALL + 60.1, WALL + 60.2));
    assert_eq!(second(&mut m, 61), [FaultDomain::Clear]);
    // Links are listed every 10 s; the new one has no results yet.
    *links.lock().unwrap() = vec![link(2, "Wi-Fi", true)];
    let shown: Vec<_> = (62..=72).map(|i| second(&mut m, i)).collect();
    assert_eq!(shown.last().unwrap(), &[FaultDomain::Checking]);
}

#[test]
fn an_announced_sleep_is_one_pause() {
    let fake = Fake::default();
    let slept = fake.slept.clone();
    let mut m = monitor(fake, false);
    let t0 = Instant::now();
    m.tick(t0, WALL);
    m.command(Command::Suspend(WALL + 1.0));
    *slept.lock().unwrap() = 3600.0;
    m.command(Command::Resume(WALL + 3601.0));
    m.tick(t0 + Duration::from_secs(1), WALL + 3601.5);
    assert_eq!(pauses(&m).len(), 1);
}

#[test]
fn a_resume_with_no_suspend_before_it_still_finds_the_sleep() {
    let fake = Fake::default();
    let slept = fake.slept.clone();
    let mut m = monitor(fake, false);
    let t0 = Instant::now();
    m.tick(t0, WALL);
    *slept.lock().unwrap() = 900.0;
    m.command(Command::Resume(WALL + 901.0));
    m.tick(t0 + Duration::from_secs(1), WALL + 901.5);
    let p = pauses(&m);
    assert_eq!(p.len(), 1);
    assert_eq!(p[0].begin, WALL);
}

fn link(luid: u64, alias: &str, default_route: bool) -> model::Link {
    model::Link {
        id: model::LinkId {
            luid,
            gateway: Some("192.168.1.1".parse().unwrap()),
            gateway_mac: Some([2, 0, 0, 0, 0, luid as u8]),
        },
        alias: alias.into(),
        kind: model::LinkKind::Ethernet,
        index_v4: luid as u32,
        index_v6: 0,
        source_v4: None,
        source_v6: None,
        default_route,
    }
}

#[test]
fn probe_groups_run_on_the_followed_link_alone() {
    let links = [link(1, "Ethernet", true), link(2, "Wi-Fi", false)];
    let mut c = Config::default();
    let on = |c: &Config| -> Vec<Option<u64>> {
        let mut luids: Vec<_> = groups_on(c, &links)
            .iter()
            .map(|g| g.link.as_ref().map(|l| l.id.luid))
            .collect();
        luids.dedup();
        luids
    };
    assert_eq!(on(&c), [Some(1)]);
    c.diagnostics.via = "Wi-Fi".into();
    assert_eq!(on(&c), [Some(2)]);
    c.diagnostics.via = "auto".into();
    assert!(groups_on(&c, &[]).iter().all(|g| g.link.is_none()));
}

#[test]
fn a_hop_trace_set_to_an_adapter_runs_there_and_nowhere_else() {
    let links = [link(1, "Ethernet", true), link(2, "Wi-Fi", false)];
    let pinned: Probe = "trace://9.9.9.9?via=Wi-Fi".parse().unwrap();
    let mut c = Config::default();
    c.groups[0].probes.push(config::Row::new(pinned.clone()));
    let on = |links: &[model::Link]| -> Vec<u64> {
        groups_on(&c, links)
            .iter()
            .filter(|g| g.probes.contains(&pinned))
            .map(|g| g.link.as_ref().unwrap().id.luid)
            .collect()
    };
    assert_eq!(on(&links), [2]);
    assert!(on(&links[..1]).is_empty(), "never falls back to another");
    assert_ne!(
        groups_on(&c, &links),
        groups_on(&c, &links[..1]),
        "the Prober is told when the adapter comes or goes"
    );
}

#[test]
fn the_followed_link_is_the_pinned_adapter_s_else_the_default_route_s() {
    let links = [link(1, "Ethernet", false), link(2, "Wi-Fi", true)];
    let mut c = Config::default();
    assert_eq!(followed(&c, &links), Some(links[1].id.clone()));
    c.diagnostics.via = "Ethernet".into();
    assert_eq!(followed(&c, &links), Some(links[0].id.clone()));
    assert_eq!(followed(&c, &[]), None);
    assert_eq!(via_missing(&c, &links), None);
    c.diagnostics.via = "Wi-Fi 2".into();
    assert_eq!(
        followed(&c, &links),
        None,
        "a missing pinned adapter is not replaced"
    );
    assert_eq!(via_missing(&c, &links).as_deref(), Some("Wi-Fi 2"));
}

#[test]
fn links_reach_the_panel_and_history_follows_one() {
    let fake = Fake::default();
    *fake.links.lock().unwrap() = vec![link(1, "Ethernet", true)];
    let mut m = monitor(fake, false);
    m.tick(Instant::now(), WALL);
    let s = m.shared.lock().unwrap();
    assert_eq!(s.links.len(), 1);
    assert_eq!(s.history.followed(), Some(&s.links[0].id));
}

#[test]
fn links_known_at_start_leave_no_unlinked_series() {
    let fake = Fake::default();
    *fake.links.lock().unwrap() = vec![link(1, "Wi-Fi", true)];
    let mut m = monitor(fake, false);
    // A Round from before the Prober learned the Links went where the OS routed it: the
    // default-route Link.
    m.round(round(WALL + 0.1, WALL + 0.2));
    let s = m.shared.lock().unwrap();
    assert_eq!(s.links.len(), 1);
    let keys = s.history.series_keys();
    assert_eq!(keys.len(), 1);
    assert_eq!(keys[0].0, Some(s.links[0].id.clone()));
}

fn round_on(link: &model::Link, start: f64, end: f64) -> probe::Round {
    probe::Round {
        link: Some(link.id.clone()),
        ..round(start, end)
    }
}

#[test]
fn a_link_that_appears_waits_its_settle_and_the_others_go_on() {
    let fake = Fake::default();
    let wired = link(1, "Ethernet", true);
    *fake.links.lock().unwrap() = vec![wired.clone()];
    let links = fake.links.clone();
    let mut m = monitor(fake, false);
    let t0 = Instant::now();
    m.tick(t0, WALL);
    let wifi = link(2, "Wi-Fi", false);
    links.lock().unwrap().push(wifi.clone());
    // Links are listed every 10 s; tick each second, as the loop does, so no gap reads as sleep.
    for i in 1..=10 {
        m.tick(t0 + Duration::from_secs(i), WALL + i as f64);
    }
    m.round(round_on(&wifi, WALL + 10.5, WALL + 10.6));
    m.round(round_on(&wired, WALL + 10.5, WALL + 10.6));
    m.round(round_on(
        &wifi,
        WALL + 10.0 + settle() + 0.1,
        WALL + 10.0 + settle() + 0.2,
    ));
    let h = &m.shared.lock().unwrap().history;
    let on = |l: &model::Link| {
        h.recent(&history::Key::Probe(Some(l.id.clone()), icmp_1111()), 10)
            .len()
    };
    assert_eq!((on(&wired), on(&wifi)), (1, 1));
    assert!(
        h.pauses().iter().all(|p| p.begin < 1.0),
        "a Link settle is not a Pause"
    );
}

#[test]
fn under_a_vpn_the_gateway_probes_are_the_carrying_link_s() {
    let mut vpn = link(3, "WireGuard", true);
    vpn.kind = model::LinkKind::Vpn;
    vpn.id.gateway = None;
    let wifi = link(2, "Wi-Fi", false);
    let mut h = History::open_at(None, Config::default().history_limits(), 0.0, false);
    let gw: model::Probe = "icmp://gateway".parse().unwrap();
    let one = icmp_1111();
    for t in AT - 20..AT {
        let r = |p: &model::Probe, rtt| model::ProbeResult {
            probe: p.clone(),
            at: t,
            rtt_ms: rtt,
        };
        h.record_round(Some(&wifi.id), &[r(&gw, None)], &[]);
        h.record_round(
            Some(&vpn.id),
            &[r(&gw, Some(40.0)), r(&one, Some(30.0))],
            &[],
        );
    }
    h.set_followed(Some(vpn.id.clone()), AT);
    let (members, via_vpn) = verdict_members(&h, &Config::default(), &[vpn, wifi], AT);
    assert!(via_vpn);
    let gateway: Vec<_> = members.iter().filter(|m| m.probe == gw).collect();
    assert_eq!(gateway.len(), 1);
    assert_eq!(
        gateway[0].stat.loss, 1.0,
        "the Wi-Fi Gateway's, not the tunnel's"
    );
    assert!(
        members
            .iter()
            .any(|m| m.probe == one && m.role == Role::IcmpIp4)
    );
}

#[test]
fn the_public_address_reaches_the_panel_and_refreshes_when_the_links_change() {
    use probe::public::Reading;
    let fake = Fake {
        public: Some([Reading::None, Reading::None]),
        ..Fake::default()
    };
    let refreshes = fake.public_refreshes.clone();
    let links = fake.links.clone();
    let mut m = monitor(fake, false);
    let t0 = Instant::now();
    m.tick(t0, WALL);
    assert_eq!(
        m.shared.lock().unwrap().public,
        Some([Reading::None, Reading::None])
    );
    assert_eq!(refreshes.load(Ordering::Relaxed), 0);
    links.lock().unwrap().push(link(2, "Wi-Fi", true));
    ticks(&mut m, t0, 1..=10);
    assert_eq!(refreshes.load(Ordering::Relaxed), 1);
}

#[test]
fn each_link_s_throughput_is_recorded_under_that_link() {
    let wifi = link(2, "Wi-Fi", true);
    let fake = Fake {
        link_rates: vec![model::LinkRate {
            luid: 2,
            down: 5000.0,
            up: 300.0,
        }],
        ..Fake::default()
    };
    *fake.links.lock().unwrap() = vec![wifi.clone()];
    let watched = fake.watched_links.clone();
    let mut m = monitor(fake, false);
    m.tick(Instant::now(), WALL);
    assert_eq!(*watched.lock().unwrap(), [2]);
    let h = &m.shared.lock().unwrap().history;
    let down = h.recent(&history::Key::LinkMetric(wifi.id, Metric::NetDown), 5);
    assert_eq!(down, [Some(5000.0)]);
}

#[test]
fn a_probe_the_os_refused_is_denied_on_its_link_not_lost() {
    let wifi = link(2, "Wi-Fi", false);
    let mut m = monitor(Fake::default(), false);
    let primary = icmp_1111();
    m.round(probe::Round {
        probes: vec![],
        denied: vec![primary.clone()],
        ..round_on(&wifi, WALL + 0.1, WALL + 0.2)
    });
    let h = &m.shared.lock().unwrap().history;
    assert!(h.denied_on(Some(&wifi.id), &primary, AT));
    assert!(
        h.recent(&history::Key::Probe(Some(wifi.id.clone()), primary), 10)
            .is_empty(),
        "nothing recorded, not a loss"
    );
}
