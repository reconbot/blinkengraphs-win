//! Runs Probe Groups on their own threads and streams results over a channel. No admin rights needed (ADR 0002).

pub mod captive;
mod dns;
pub mod http;
pub mod names;
mod net;
pub use net::ms as rtt_ms;
pub mod public;
mod resolve;
#[cfg_attr(not(windows), allow(dead_code))]
mod trace;
pub mod transport;
#[cfg(windows)]
mod win;

/// Whether the OS has a route for this IP version. A Probe to a Target of a version without
/// one is not sent (spec `rules/probe-stats.md`).
pub fn family_up(v6: bool) -> bool {
    #[cfg(windows)]
    return win::family_up(v6);
    #[cfg(not(windows))]
    {
        let _ = v6;
        true
    }
}

/// Whether any network path exists. Without one, Probes pause and the Verdict reports Offline
/// (spec `rules/verdict.md`).
pub fn path_up() -> bool {
    family_up(false) || family_up(true)
}

/// The Links up now. Off Windows none are listed, and every Probe goes where the OS routes it.
pub fn links() -> Vec<Link> {
    #[cfg(windows)]
    return win::links();
    #[cfg(not(windows))]
    Vec::new()
}

use model::{HopResult, Link, LinkId, Probe, ProbeResult, Protocol, Target};
use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    sync::{
        Arc, Condvar, Mutex,
        mpsc::{Receiver, Sender, channel},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use trace::{Hop, PathMemory};
pub use transport::{
    DnsAnswer, Echo, HttpAnswer, HttpTiming, Sent, SystemTransport, TcpAnswer, Transport,
    icmp_status,
};

/// What every Probe Group shares, from the merged defaults (spec `defaults.json`).
#[derive(Clone, Debug, PartialEq)]
pub struct Limits {
    /// A Probe's timeout is its interval, capped here.
    pub max_timeout: Duration,
    /// The name DNS Probes ask for.
    pub dns_query_name: String,
    /// Hop Traces send up to this TTL...
    pub max_ttl: u8,
    /// ...and sweep all of them again this often, beyond the last known path length.
    pub full_sweep_every: Duration,
}
const MIN_INTERVAL: Duration = Duration::from_millis(10);

#[derive(Clone, Debug)]
pub struct ProbeGroup {
    pub name: String,
    pub interval: Duration,
    pub probes: Vec<Probe>,
    pub traces: Vec<Probe>,
    /// The Link every Probe leaves from, or `None` to let the OS route each one.
    pub link: Option<Link>,
}

/// Everything one Round measured. It arrives whole, once its last Probe ends, so a Round a
/// Pause cut can be dropped (spec `rules/history.md`, Pauses).
#[derive(Clone, Debug, PartialEq)]
pub struct Round {
    /// Whole Unix seconds when the Round started; every result carries it.
    pub at: u64,
    /// Unix seconds when the Round started and when its last Probe ended.
    pub start: f64,
    pub end: f64,
    /// The Link it was measured on.
    pub link: Option<LinkId>,
    pub probes: Vec<ProbeResult>,
    pub hops: Vec<HopResult>,
    /// Probes the OS refused to send: `denied`, recorded as neither reply nor loss.
    pub denied: Vec<Probe>,
    /// HTTPS Probes whose TLS handshake or certificate check failed: `failed`, not a loss.
    pub failed: Vec<Probe>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Round(Round),
    Resolved {
        target: Target,
        addr: Option<IpAddr>,
    },
}

pub struct Prober {
    shared: Arc<Shared>,
    threads: Mutex<Vec<JoinHandle<()>>>,
}

struct Control {
    generation: u64,
    paused: bool,
    stopped: bool,
}

struct Shared {
    control: Mutex<Control>,
    wake: Condvar,
    tx: Sender<Event>,
    resolver: resolve::Resolver,
    limits: Limits,
    net: Box<dyn Transport>,
}

impl Prober {
    pub fn start(groups: Vec<ProbeGroup>, limits: Limits) -> (Prober, Receiver<Event>) {
        Self::start_with(groups, limits, SystemTransport::default())
    }

    /// With a scripted network in tests.
    pub fn start_with(
        groups: Vec<ProbeGroup>,
        limits: Limits,
        net: impl Transport,
    ) -> (Prober, Receiver<Event>) {
        let (tx, rx) = channel();
        let prober = Prober {
            shared: Arc::new(Shared {
                control: Mutex::new(Control {
                    generation: 0,
                    paused: false,
                    stopped: false,
                }),
                wake: Condvar::new(),
                tx,
                resolver: Default::default(),
                limits,
                net: Box::new(net),
            }),
            threads: Mutex::new(Vec::new()),
        };
        prober.spawn(0, groups);
        (prober, rx)
    }

    /// No Probe or Hop event from the old groups arrives after this returns. Names are looked
    /// up again, as the engine calls this when the followed Link changes.
    pub fn reconfigure(&self, groups: Vec<ProbeGroup>) {
        self.shared.resolver.expire();
        let generation = {
            let mut c = self.shared.control.lock().unwrap();
            c.generation += 1;
            c.generation
        };
        self.shared.wake.notify_all();
        self.spawn(generation, groups);
    }

    /// No Probe or Hop event arrives after pausing returns.
    pub fn set_paused(&self, paused: bool) {
        self.shared.control.lock().unwrap().paused = paused;
        self.shared.wake.notify_all();
    }

    fn spawn(&self, generation: u64, groups: Vec<ProbeGroup>) {
        let mut threads = self.threads.lock().unwrap();
        threads.retain(|t| !t.is_finished());
        for group in groups {
            let shared = self.shared.clone();
            let handle = thread::Builder::new()
                .name(format!("probe {}", group.name))
                .spawn(move || run(&shared, generation, group))
                .expect("spawn probe thread");
            threads.push(handle);
        }
    }
}

impl Drop for Prober {
    fn drop(&mut self) {
        self.shared.control.lock().unwrap().stopped = true;
        self.shared.wake.notify_all();
        for t in self.threads.get_mut().unwrap().drain(..) {
            let _ = t.join();
        }
    }
}

impl Shared {
    fn emit(&self, generation: u64, event: Event) {
        let c = self.control.lock().unwrap();
        if !c.stopped && !c.paused && c.generation == generation {
            let _ = self.tx.send(event);
        }
    }

    fn resolve(&self, target: &Target) -> Option<IpAddr> {
        self.resolver.resolve(
            target,
            |t| self.net.lookup(t),
            |addr| {
                if !self.control.lock().unwrap().stopped {
                    let _ = self.tx.send(Event::Resolved {
                        target: target.clone(),
                        addr,
                    });
                }
            },
        )
    }
}

/// When the round after one that began `begin` into the schedule is due: the next tick of the
/// grid `k × interval`. A round that finds it already passed starts at once, so missed ticks
/// are skipped rather than queued (spec `rules/history.md`, Timing).
pub fn next_round(interval: Duration, begin: Duration) -> Duration {
    let k = begin.as_nanos() / interval.as_nanos().max(1);
    interval * (k as u32 + 1)
}

fn run(shared: &Shared, generation: u64, group: ProbeGroup) {
    let interval = group.interval.max(MIN_INTERVAL);
    let mut ticker = Ticker::new(group, &shared.limits);
    let mut start = Instant::now();
    let mut next = start;
    loop {
        {
            let mut c = shared.control.lock().unwrap();
            loop {
                if c.stopped || c.generation != generation {
                    return;
                }
                if c.paused {
                    c = shared.wake.wait(c).unwrap();
                    start = Instant::now();
                    next = start;
                    continue;
                }
                let now = Instant::now();
                if now >= next {
                    break;
                }
                c = shared.wake.wait_timeout(c, next - now).unwrap().0;
            }
        }
        let begin = Instant::now();
        ticker.tick(shared, generation, interval.min(shared.limits.max_timeout));
        next = start + next_round(interval, begin - start);
    }
}

struct Ticker {
    group: ProbeGroup,
    paths: Vec<PathMemory>,
}

impl Ticker {
    fn new(group: ProbeGroup, limits: &Limits) -> Self {
        Ticker {
            paths: group
                .traces
                .iter()
                .map(|_| PathMemory::new(limits.max_ttl, limits.full_sweep_every))
                .collect(),
            group,
        }
    }

    fn tick(&mut self, shared: &Shared, generation: u64, timeout: Duration) {
        let net = &*shared.net;
        let (v4_up, v6_up) = (net.family_up(false), net.family_up(true));
        // No path at all: the Verdict says Offline, and no Probe counts as lost.
        if !v4_up && !v6_up {
            return;
        }
        let start = model::now_f64();
        let at = start as u64;
        #[derive(Default)]
        struct Results {
            probes: Vec<ProbeResult>,
            hops: Vec<HopResult>,
            denied: Vec<Probe>,
            failed: Vec<Probe>,
        }
        let results: Mutex<Results> = Mutex::default();
        let via = self.group.link.as_ref();
        let mut addrs: HashMap<&Target, Option<IpAddr>> = HashMap::new();
        for p in self.group.probes.iter().chain(&self.group.traces) {
            if !addrs.contains_key(&p.target) {
                // A Link's Gateway is its own, not the default route's.
                let addr = match (&p.target, via.and_then(|l| l.id.gateway)) {
                    (Target::Gateway, Some(g)) => Some(g),
                    _ => shared.resolve(&p.target),
                };
                addrs.insert(&p.target, addr);
            }
        }
        // A Target whose IP version has no route, or that this Link doesn't route, is
        // skipped: absent, not lost.
        let reachable = |t: &Target| match addrs[t] {
            Some(ip) => {
                (if ip.is_ipv6() { v6_up } else { v4_up }) && via.is_none_or(|l| net.routes(l, ip))
            }
            None => true,
        };
        let emit_probe = |probe: &Probe, sent: Sent<Duration>| {
            let mut r = results.lock().unwrap();
            let rtt = match sent {
                Sent::Denied => return r.denied.push(probe.clone()),
                Sent::Failed => return r.failed.push(probe.clone()),
                Sent::Reply(d) => Some(d),
                Sent::Lost => None,
            };
            r.probes.push(ProbeResult {
                probe: probe.clone(),
                at,
                rtt_ms: rtt.map(net::ms),
            });
        };
        let emit_hops = |trace: &Probe, hops: Vec<Hop>| {
            for h in hops {
                let hop = HopResult {
                    trace: trace.clone(),
                    at,
                    ttl: h.ttl,
                    addr: h.addr,
                    rtt_ms: h.rtt_ms,
                    reached: h.reached,
                };
                results.lock().unwrap().hops.push(hop);
            }
        };

        let (icmp_paths, tcp_paths): (Vec<_>, Vec<_>) = self
            .group
            .traces
            .iter()
            .zip(self.paths.iter_mut())
            .filter(|(t, _)| reachable(&t.target))
            .partition(|(t, _)| t.protocol == Protocol::Icmp);

        thread::scope(|s| {
            for probe in &self.group.probes {
                if !reachable(&probe.target) {
                    continue;
                }
                let addr = addrs[&probe.target];
                let port = match probe.protocol {
                    Protocol::Tcp(port) | Protocol::Udp(port) => port,
                    Protocol::Dns => 53,
                    Protocol::Https => 443,
                    Protocol::Icmp => continue,
                };
                let emit_probe = &emit_probe;
                s.spawn(move || {
                    let sent = addr.map_or(Sent::Lost, |ip| {
                        let sa = SocketAddr::new(ip, port);
                        match probe.protocol {
                            Protocol::Dns => net
                                .dns(via, sa, timeout, &shared.limits.dns_query_name)
                                .map(|a| a.rtt),
                            Protocol::Udp(_) => net.udp(via, sa, timeout),
                            Protocol::Https => match https_url(&probe.target) {
                                Some(url) => net.http(&url, timeout).map(|a| a.rtt),
                                None => Sent::Lost,
                            },
                            _ => net.tcp(via, sa, timeout).map(|a| a.rtt),
                        }
                    });
                    emit_probe(probe, sent);
                });
            }

            for (trace, path) in tcp_paths {
                let (Protocol::Tcp(port), Some(IpAddr::V4(ip))) =
                    (trace.protocol, addrs[&trace.target])
                else {
                    continue;
                };
                let emit_hops = &emit_hops;
                s.spawn(move || {
                    let now = Instant::now();
                    let swept = path.max_ttl(now);
                    if let Some(hops) = net.tcp_trace(via, ip, port, swept, timeout) {
                        emit_hops(trace, path.record(swept, hops, now));
                    }
                });
            }

            let probes: Vec<&Probe> = self
                .group
                .probes
                .iter()
                .filter(|p| p.protocol == Protocol::Icmp && reachable(&p.target))
                .collect();
            icmp_tick(
                net,
                via,
                &probes,
                icmp_paths,
                &addrs,
                timeout,
                &emit_probe,
                &emit_hops,
            );
        });
        let Results {
            probes,
            hops,
            denied,
            failed,
        } = results.into_inner().unwrap();
        if !probes.is_empty() || !hops.is_empty() || !denied.is_empty() || !failed.is_empty() {
            let round = Round {
                at,
                start,
                end: model::now_f64(),
                link: self.group.link.as_ref().map(|l| l.id.clone()),
                probes,
                hops,
                denied,
                failed,
            };
            shared.emit(generation, Event::Round(round));
        }
    }
}

/// `https://<target>/`, an IPv6 literal in brackets (spec `rules/probe-group.md`, The HTTPS
/// Probe). A name stays a name, so the certificate is checked against it.
pub fn https_url(target: &Target) -> Option<http::Url> {
    let host = match target {
        Target::Addr(IpAddr::V6(a)) => format!("[{a}]"),
        Target::Addr(a) => a.to_string(),
        Target::Name(n) => n.clone(),
        Target::Gateway | Target::SystemResolver => return None,
    };
    http::Url::parse(&format!("https://{host}/"))
}

/// ICMP Probes and ICMP Hop Traces go out as one batch, so a trace's TTLs and the Probes
/// share one timeout instead of queueing.
#[allow(clippy::too_many_arguments)]
fn icmp_tick(
    net: &dyn Transport,
    via: Option<&Link>,
    probes: &[&Probe],
    traces: Vec<(&Probe, &mut PathMemory)>,
    addrs: &HashMap<&Target, Option<IpAddr>>,
    timeout: Duration,
    emit_probe: &impl Fn(&Probe, Sent<Duration>),
    emit_hops: &impl Fn(&Probe, Vec<Hop>),
) {
    enum Tag {
        Probe(usize),
        Hop(usize, u8),
    }
    let mut requests: Vec<(IpAddr, u8)> = Vec::new();
    let mut tags = Vec::new();
    let mut unresolved = Vec::new();
    for (i, probe) in probes.iter().enumerate() {
        match addrs[&probe.target] {
            Some(ip) => {
                requests.push((ip, 128));
                tags.push(Tag::Probe(i));
            }
            None => unresolved.push(*probe),
        }
    }
    let now = Instant::now();
    let mut swept = Vec::new();
    for (i, (trace, path)) in traces.iter().enumerate() {
        let max = path.max_ttl(now);
        swept.push(max);
        if let Some(ip) = addrs[&trace.target] {
            for ttl in 1..=max {
                requests.push((ip, ttl));
                tags.push(Tag::Hop(i, ttl));
            }
        }
    }
    if requests.is_empty() && unresolved.is_empty() {
        return;
    }
    let Some(replies) = net.echo(via, &requests, timeout) else {
        return;
    };
    for probe in unresolved {
        emit_probe(probe, Sent::Lost);
    }
    let mut hops: Vec<Vec<Hop>> = traces.iter().map(|_| Vec::new()).collect();
    for (tag, reply) in tags.into_iter().zip(replies) {
        match tag {
            Tag::Probe(i) => emit_probe(
                probes[i],
                match reply {
                    Sent::Reply(r) if r.reached => Sent::Reply(r.rtt),
                    Sent::Reply(_) => Sent::Lost,
                    other => other.map(|r| r.rtt),
                },
            ),
            // A hop that couldn't be sent measured nothing.
            Tag::Hop(_, _) if reply == Sent::Denied => {}
            Tag::Hop(i, ttl) => {
                let reply = reply.reply();
                hops[i].push(Hop {
                    ttl,
                    addr: reply.map(|r| r.from),
                    rtt_ms: reply.map(|r| net::ms(r.rtt)),
                    reached: reply.is_some_and(|r| r.reached),
                })
            }
        }
    }
    for (((trace, path), hops), swept) in traces.into_iter().zip(hops).zip(swept) {
        if !hops.is_empty() {
            emit_hops(trace, path.record(swept, hops, now));
        }
    }
}
