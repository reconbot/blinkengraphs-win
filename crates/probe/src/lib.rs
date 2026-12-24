//! Runs Probe Groups on their own threads and streams results over a channel. No admin rights needed (ADR 0002).

pub mod captive;
mod dns;
pub mod http;
pub mod names;
mod net;
pub use net::ms as rtt_ms;
#[cfg(target_os = "linux")]
mod linux;
pub mod public;
mod resolve;
#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
mod trace;
pub mod transport;
#[cfg(windows)]
mod win;

/// Whether the OS has a route for this IP version. A Probe to a Target of a version without
/// one is not sent (spec `rules/probe-stats.md`).
pub fn family_up(v6: bool) -> bool {
    #[cfg(windows)]
    return win::family_up(v6);
    #[cfg(target_os = "linux")]
    return linux::family_up(v6);
    #[cfg(not(any(windows, target_os = "linux")))]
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

/// The Links up now. Elsewhere none are listed, and every Probe goes where the OS routes it.
pub fn links() -> Vec<Link> {
    #[cfg(windows)]
    return win::links();
    #[cfg(target_os = "linux")]
    return linux::links();
    #[cfg(not(any(windows, target_os = "linux")))]
    Vec::new()
}

/// Why this user can't send ICMP, and what would let them, or `None` when they can.
pub fn icmp_blocked() -> Option<&'static str> {
    #[cfg(target_os = "linux")]
    if !linux::may_ping() {
        return Some(
            "Linux doesn't let this user ping, so ICMP Probes and Hop Traces are skipped. \
             To allow it: sudo sysctl -w net.ipv4.ping_group_range=\"0 2147483647\"",
        );
    }
    None
}

use model::{Family, HopResult, Link, LinkId, Probe, ProbeResult, Scheme, Target};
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
    DnsAnswer, Echo, HttpAnswer, HttpGet, HttpTiming, Sent, SystemTransport, TcpAnswer, Transport,
    icmp_status,
};

/// What every Probe Group shares, from the merged defaults (spec `defaults.json`).
#[derive(Clone, Debug, PartialEq)]
pub struct Limits {
    /// A Probe's timeout is at most this.
    pub max_timeout: Duration,
    /// Hop Traces send up to this TTL...
    pub max_ttl: u8,
    /// ...and sweep all of them again this often, beyond the last known path length.
    pub full_sweep_every: Duration,
}
const MIN_INTERVAL: Duration = Duration::from_millis(10);

/// Probes that share an interval, a timeout and a Link, so one thread fires them together.
/// Local and `public` Probes are not the Prober's: the engine measures those.
#[derive(Clone, Debug, PartialEq)]
pub struct ProbeGroup {
    pub name: String,
    pub interval: Duration,
    pub timeout: Duration,
    pub probes: Vec<Probe>,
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
    /// The answers of plain `http://` Probes, which the Captive-portal member reads.
    pub http: Vec<(Probe, HttpGet)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Round(Round),
    Resolved {
        target: Target,
        family: Family,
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

    pub fn paused(&self) -> bool {
        self.shared.control.lock().unwrap().paused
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

    fn resolve(&self, target: &Target, family: Family) -> Option<IpAddr> {
        self.resolver.resolve(
            target,
            family,
            |t| self.net.lookup(t, family),
            |addr| {
                if !self.control.lock().unwrap().stopped {
                    let _ = self.tx.send(Event::Resolved {
                        target: target.clone(),
                        family,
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
        let timeout = ticker
            .group
            .timeout
            .min(interval)
            .min(shared.limits.max_timeout);
        ticker.tick(shared, generation, timeout);
        next = start + next_round(interval, begin - start);
    }
}

struct Ticker {
    group: ProbeGroup,
    /// One per ICMP or TCP trace, in `group.probes` order.
    paths: Vec<PathMemory>,
}

fn is_trace(p: &Probe) -> bool {
    matches!(p.scheme, Scheme::Trace { .. })
}

impl Ticker {
    fn new(mut group: ProbeGroup, limits: &Limits) -> Self {
        group
            .probes
            .retain(|p| !p.is_local() && p.scheme != Scheme::Public);
        Ticker {
            paths: group
                .probes
                .iter()
                .filter(|p| is_trace(p))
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
            http: Vec<(Probe, HttpGet)>,
        }
        let results: Mutex<Results> = Mutex::default();
        let via = self.group.link.as_ref();
        let mut addrs: HashMap<&Probe, IpAddr> = HashMap::new();
        for p in &self.group.probes {
            // A Link's Gateway is its own, not the default route's; a Link with none, such as a
            // cellular one, sends no Gateway Probe.
            let addr = match (&p.target, via) {
                (Target::Gateway, Some(l)) => l.id.gateway,
                _ => shared.resolve(&p.target, p.family()),
            };
            // A name that doesn't resolve sends nothing and records nothing (spec
            // `rules/probe.md`, Results).
            if let Some(a) = addr {
                addrs.insert(p, a);
            }
        }
        // A family with no route, or a host this Link doesn't route, is skipped: absent, not lost.
        let reachable = |p: &Probe| {
            addrs.get(p).is_some_and(|&ip| {
                (if ip.is_ipv6() { v6_up } else { v4_up }) && via.is_none_or(|l| net.routes(l, ip))
            })
        };
        let emit_probe = |probe: &Probe, sent: Sent<Duration>| {
            let mut r = results.lock().unwrap();
            let rtt = match sent {
                Sent::Denied => return r.denied.push(probe.clone()),
                Sent::Reply(d) => Some(d),
                // A TLS failure is a failure, like a timeout (spec `rules/probe-stats.md`).
                Sent::Lost | Sent::Failed => None,
            };
            r.probes.push(ProbeResult {
                probe: probe.clone(),
                at,
                rtt_ms: rtt.map(net::ms),
            });
        };
        // A trace's own result: the host answered this Round (spec `rules/hop-trace.md`).
        let emit_hops = |trace: &Probe, hops: Vec<Hop>| {
            let rtt = hops
                .iter()
                .filter(|h| h.reached)
                .min_by_key(|h| h.ttl)
                .and_then(|h| h.rtt_ms);
            let mut r = results.lock().unwrap();
            r.probes.push(ProbeResult {
                probe: trace.clone(),
                at,
                rtt_ms: rtt,
            });
            for h in hops {
                r.hops.push(HopResult {
                    trace: trace.clone(),
                    at,
                    ttl: h.ttl,
                    addr: h.addr,
                    rtt_ms: h.rtt_ms,
                    reached: h.reached,
                });
            }
        };

        let traces = self.group.probes.iter().filter(|p| is_trace(p));
        let (icmp_paths, tcp_paths): (Vec<_>, Vec<_>) = traces
            .zip(self.paths.iter_mut())
            .filter(|(t, _)| reachable(t))
            .partition(|(t, _)| t.scheme == Scheme::Trace { tcp: None });

        thread::scope(|s| {
            for probe in &self.group.probes {
                if !reachable(probe) || matches!(probe.scheme, Scheme::Icmp | Scheme::Trace { .. })
                {
                    continue;
                }
                let ip = addrs[probe];
                let Some(port) = probe.port() else { continue };
                let emit_probe = &emit_probe;
                let results = &results;
                s.spawn(move || {
                    let sa = SocketAddr::new(ip, port);
                    let sent = match &probe.scheme {
                        Scheme::Dns { .. } => net
                            .dns(via, sa, timeout, &probe.dns_query().unwrap_or_default())
                            .map(|a| a.rtt),
                        Scheme::Http { tls: true, .. } => match url(probe) {
                            Some(u) => net.http(&u, timeout).map(|a| a.rtt),
                            None => Sent::Lost,
                        },
                        // Plain HTTP is a GET, whose answer a captive portal shows itself in.
                        Scheme::Http { tls: false, .. } => match url(probe) {
                            Some(u) => {
                                let got = net.get(via, sa, &u, timeout);
                                if let Sent::Reply(g) = got {
                                    results.lock().unwrap().http.push((probe.clone(), g));
                                }
                                got.map(|g| g.rtt)
                            }
                            None => Sent::Lost,
                        },
                        _ => net.tcp(via, sa, timeout).map(|a| a.rtt),
                    };
                    emit_probe(probe, sent);
                });
            }

            for (trace, path) in tcp_paths {
                let (Scheme::Trace { tcp: Some(port) }, Some(IpAddr::V4(ip))) =
                    (&trace.scheme, addrs.get(trace))
                else {
                    continue;
                };
                let emit_hops = &emit_hops;
                s.spawn(move || {
                    let now = Instant::now();
                    let swept = path.max_ttl(now);
                    if let Some(hops) = net.tcp_trace(via, *ip, *port, swept, timeout) {
                        emit_hops(trace, path.record(swept, hops, now));
                    }
                });
            }

            let probes: Vec<&Probe> = self
                .group
                .probes
                .iter()
                .filter(|p| p.scheme == Scheme::Icmp && reachable(p))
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
            http,
        } = results.into_inner().unwrap();
        if !probes.is_empty() || !hops.is_empty() || !denied.is_empty() {
            let round = Round {
                at,
                start,
                end: model::now_f64(),
                link: self.group.link.as_ref().map(|l| l.id.clone()),
                probes,
                hops,
                denied,
                http,
            };
            shared.emit(generation, Event::Round(round));
        }
    }
}

/// The request an `http://` or `https://` Probe sends. A name stays a name, so the certificate
/// is checked against it; an IP is checked against the certificate's IP addresses.
pub fn url(p: &Probe) -> Option<http::Url> {
    let Scheme::Http { tls, path, .. } = &p.scheme else {
        return None;
    };
    let host = match &p.target {
        Target::Addr(a) => a.to_string(),
        Target::Name(n) => n.clone(),
        _ => return None,
    };
    Some(http::Url {
        tls: *tls,
        host,
        port: p.port()?,
        path: path.clone(),
    })
}

/// ICMP Probes and ICMP Hop Traces go out as one batch, so a trace's TTLs and the Probes
/// share one timeout instead of queueing.
#[allow(clippy::too_many_arguments)]
fn icmp_tick(
    net: &dyn Transport,
    via: Option<&Link>,
    probes: &[&Probe],
    traces: Vec<(&Probe, &mut PathMemory)>,
    addrs: &HashMap<&Probe, IpAddr>,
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
    for (i, probe) in probes.iter().enumerate() {
        requests.push((addrs[*probe], 128));
        tags.push(Tag::Probe(i));
    }
    let now = Instant::now();
    let mut swept = Vec::new();
    for (i, (trace, path)) in traces.iter().enumerate() {
        let max = path.max_ttl(now);
        swept.push(max);
        for ttl in 1..=max {
            requests.push((addrs[*trace], ttl));
            tags.push(Tag::Hop(i, ttl));
        }
    }
    if requests.is_empty() {
        return;
    }
    let Some(replies) = net.echo(via, &requests, timeout) else {
        return;
    };
    let mut hops: Vec<Vec<Hop>> = traces.iter().map(|_| Vec::new()).collect();
    let mut denied = vec![false; traces.len()];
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
            Tag::Hop(i, _) if reply == Sent::Denied => denied[i] = true,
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
    for ((((trace, path), hops), swept), denied) in
        traces.into_iter().zip(hops).zip(swept).zip(denied)
    {
        if !hops.is_empty() {
            emit_hops(trace, path.record(swept, hops, now));
        } else if denied {
            emit_probe(trace, Sent::Denied);
        }
    }
}
