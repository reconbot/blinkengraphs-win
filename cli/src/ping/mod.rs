//! `blinkengraphs ping`: a live graph of each host's round trips, as gping draws, and the hops
//! to it, as mtr lists them. The command line probes on its own; the tray needn't run.

pub mod stats;
mod tui;

use model::Target;
use probe::{Sent, Transport};
use stats::{Column, Host, Kind, Reply};
use std::{
    io::{IsTerminal, Write},
    net::{IpAddr, SocketAddr},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Graph,
    Hops,
    Both,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Output {
    /// The full-screen view, when stdout is a console.
    Tui,
    /// A line per reply, and a report at the end.
    Plain,
    /// A JSON object per reply, and one with the report at the end.
    Json,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    /// Empty: the Probe Group's Targets.
    pub hosts: Vec<String>,
    pub kind: Kind,
    pub view: View,
    pub columns: Vec<Column>,
    pub interval: Duration,
    /// Seconds of graph.
    pub window: f64,
    /// `None` chooses: the full-screen view at a console, plain lines in a pipe.
    pub output: Option<Output>,
    /// Rounds before stopping; `None` runs until q or Ctrl+C.
    pub count: Option<u64>,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            hosts: Vec::new(),
            kind: Kind::Icmp,
            view: View::Both,
            columns: Column::ALL.to_vec(),
            interval: Duration::from_secs(1),
            window: 60.0,
            output: None,
            count: None,
        }
    }
}

/// Defaults, then `[cli.ping]` in config.toml, then the command line.
pub fn parse(args: &[String]) -> Result<Options, String> {
    let config = config::Config::read(&config::dir().join("config.toml"));
    let base = settings(&config.cli.ping).map_err(|e| format!("[cli.ping] in config.toml: {e}"))?;
    parse_over(base, args)
}

/// The settings, written as the flags they stand for so both read the same way.
fn settings(s: &config::PingSettings) -> Result<Options, String> {
    let mut args: Vec<String> = Vec::new();
    for (flag, v) in [
        ("--interval", &s.interval),
        ("--window", &s.window),
        ("--view", &s.view),
    ] {
        if let Some(v) = v {
            args.extend([flag.to_string(), v.clone()]);
        }
    }
    let mut o = parse_over(Options::default(), &args)?;
    o.hosts = s.targets.clone();
    Ok(o)
}

/// Seconds from `0.5`, `500ms`, `1s`, `2m` or `24h`.
fn seconds(v: &str) -> Option<f64> {
    let (n, unit) = match v.find(|c: char| c.is_ascii_alphabetic()) {
        Some(i) => v.split_at(i),
        None => (v, "s"),
    };
    let scale = match unit {
        "ms" => 0.001,
        "s" => 1.0,
        "m" => 60.0,
        "h" => 3600.0,
        _ => return None,
    };
    n.parse::<f64>()
        .ok()
        .filter(|n| n.is_finite())
        .map(|n| n * scale)
}

fn parse_over(mut o: Options, args: &[String]) -> Result<Options, String> {
    let mut named = Vec::new();
    let mut it = args.iter();
    let secs = |v: Option<&String>, flag: &str, min: f64| {
        v.and_then(|v| seconds(v))
            .filter(|v| *v >= min)
            .ok_or(format!("{flag} needs a duration, {min}s or more"))
    };
    while let Some(a) = it.next() {
        match a.as_str() {
            "--tcp" => {
                let port = it
                    .next()
                    .and_then(|p| p.parse::<u16>().ok())
                    .filter(|p| *p > 0);
                o.kind = Kind::Tcp(port.ok_or("--tcp needs a port")?);
            }
            "--dns" => o.kind = Kind::Dns,
            "--view" => {
                o.view = match it.next().map(String::as_str) {
                    Some("graph") => View::Graph,
                    Some("hops") => View::Hops,
                    Some("both") => View::Both,
                    _ => return Err("--view is graph, hops or both".into()),
                }
            }
            "--columns" => {
                o.columns = Column::parse_list(it.next().ok_or("--columns needs a list")?)?
            }
            "--interval" => o.interval = Duration::from_secs_f64(secs(it.next(), a, 0.2)?),
            "--window" => o.window = secs(it.next(), a, 5.0)?,
            "--plain" => o.output = Some(Output::Plain),
            "--json" => o.output = Some(Output::Json),
            "--count" | "-c" => {
                let n = it
                    .next()
                    .and_then(|n| n.parse::<u64>().ok())
                    .filter(|n| *n > 0);
                o.count = Some(n.ok_or("--count needs a number of rounds, 1 or more")?);
            }
            flag if flag.starts_with('-') => return Err(format!("unknown argument {flag}")),
            host => named.push(host.to_string()),
        }
    }
    if !named.is_empty() {
        o.hosts = named;
    }
    Ok(o)
}

/// What a round sends to each host.
pub struct Probe {
    pub timeout: Duration,
    pub max_ttl: u8,
    pub dns_name: String,
    /// Trace the path too, for the hops.
    pub trace: bool,
}

fn ms(d: Duration) -> f32 {
    (d.as_secs_f64() * 1000.0) as f32
}

/// The OS refused the send, as a VPN's firewall does to other adapters: nothing went out.
const NOT_SENT: &str = "not sent: refused by a firewall";

/// A round trip, or why there is none: a loss is `(None, None)`.
fn outcome(sent: Sent<Duration>) -> (Option<f32>, Option<String>) {
    match sent {
        Sent::Reply(d) => (Some(ms(d)), None),
        Sent::Lost => (None, None),
        Sent::Denied => (None, Some(NOT_SENT.into())),
    }
}

fn hop(e: Sent<probe::Echo>) -> stats::PathHop {
    e.reply().map(|e| (e.from, Some(ms(e.rtt)), e.reached))
}

/// One round to one host.
pub fn probe_once(t: &dyn Transport, name: &str, kind: Kind, p: &Probe) -> Reply {
    let target = Target::from(stats::host_of(name));
    let Some(addr) = t.lookup(&target) else {
        return Reply {
            rtt_ms: None,
            ..Default::default()
        };
    };
    let echo_path = |addr: IpAddr| -> Option<Vec<stats::PathHop>> {
        let reqs: Vec<(IpAddr, u8)> = (1..=p.max_ttl).map(|ttl| (addr, ttl)).collect();
        t.echo(None, &reqs, p.timeout)
            .map(|v| v.into_iter().map(hop).collect())
    };
    match kind {
        Kind::Icmp => {
            let mut reqs = vec![(addr, 128u8)];
            if p.trace {
                reqs.extend((1..=p.max_ttl).map(|ttl| (addr, ttl)));
            }
            let Some(echoes) = t.echo(None, &reqs, p.timeout) else {
                return Reply {
                    addr: Some(addr),
                    error: Some("ICMP isn't available here".into()),
                    ..Default::default()
                };
            };
            let (rtt_ms, error) = outcome(match echoes[0] {
                Sent::Reply(e) if !e.reached => Sent::Lost,
                e => e.map(|e| e.rtt),
            });
            let path = p
                .trace
                .then(|| echoes[1..].iter().copied().map(hop).collect());
            Reply {
                addr: Some(addr),
                rtt_ms,
                path,
                error,
            }
        }
        Kind::Tcp(port) => {
            let (rtt_ms, error) = outcome(t.tcp(None, SocketAddr::new(addr, port), p.timeout));
            let path = match addr {
                IpAddr::V4(v4) if p.trace => {
                    t.tcp_trace(None, v4, port, p.max_ttl, p.timeout)
                        .map(|hops| {
                            let mut path = vec![None; p.max_ttl as usize];
                            for h in hops {
                                if let (Some(a), Some(slot)) =
                                    (h.addr, path.get_mut(h.ttl.saturating_sub(1) as usize))
                                {
                                    *slot = Some((a, h.rtt_ms, h.reached));
                                }
                            }
                            path
                        })
                }
                _ => None,
            };
            Reply {
                addr: Some(addr),
                rtt_ms,
                path,
                error,
            }
        }
        Kind::Http => {
            let Some(url) = probe::http::Url::parse(name) else {
                return Reply {
                    addr: Some(addr),
                    error: Some(format!("{name} isn't an http:// or https:// URL")),
                    ..Default::default()
                };
            };
            let (rtt_ms, error) = outcome(t.http(&url, p.timeout));
            Reply {
                addr: Some(addr),
                rtt_ms,
                path: if p.trace { echo_path(addr) } else { None },
                error,
            }
        }
        Kind::Dns => {
            let (rtt_ms, error) =
                outcome(t.dns(None, SocketAddr::new(addr, 53), p.timeout, &p.dns_name));
            Reply {
                addr: Some(addr),
                rtt_ms,
                path: if p.trace { echo_path(addr) } else { None },
                error,
            }
        }
    }
}

/// The hosts being probed, which the full-screen view can add to and remove from.
pub type Targets = Arc<Mutex<Vec<(u64, String, Kind)>>>;

/// One round's replies, keyed by the id in [`Targets`], at seconds since the start.
pub struct Round {
    pub at: f64,
    pub replies: Vec<(u64, Reply)>,
}

/// Probes every target each `interval`, in parallel, until the receiver goes away.
pub fn start(
    targets: Targets,
    probe: Probe,
    interval: Duration,
    paused: Arc<AtomicBool>,
) -> mpsc::Receiver<Round> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let t = probe::SystemTransport::default();
        let begin = Instant::now();
        let mut next = begin;
        let mut links = probe::links();
        let mut listed = begin;
        loop {
            // Listed every 10 s, as the tray does: a new network may name addresses differently.
            if listed.elapsed() >= Duration::from_secs(10) {
                listed = Instant::now();
                let now = probe::links();
                if now != links {
                    probe::names::forget();
                    links = now;
                }
            }
            if !paused.load(Ordering::SeqCst) {
                let at = next.duration_since(begin).as_secs_f64();
                let list = targets.lock().unwrap().clone();
                let replies = std::thread::scope(|s| {
                    let handles: Vec<_> = list
                        .iter()
                        .map(|(id, name, kind)| {
                            let (t, probe) = (&t, &probe);
                            s.spawn(move || (*id, probe_once(t, name, *kind, probe)))
                        })
                        .collect();
                    handles.into_iter().filter_map(|h| h.join().ok()).collect()
                });
                if tx.send(Round { at, replies }).is_err() {
                    return;
                }
            }
            next += interval;
            let now = Instant::now();
            if next > now {
                std::thread::sleep(next - now);
            } else {
                next = now;
            }
        }
    });
    rx
}

/// The hosts to probe: those given, else the enabled Probe Groups' Targets.
fn hosts(o: &Options) -> Vec<String> {
    if !o.hosts.is_empty() {
        return o.hosts.clone();
    }
    let config = config::Config::read(&config::dir().join("config.toml"));
    let mut out: Vec<String> = Vec::new();
    for row in config
        .groups
        .iter()
        .filter(|g| g.enabled)
        .flat_map(|g| &g.targets)
    {
        let name = row.target.to_string();
        if !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

pub fn run(o: Options) -> Result<(), String> {
    let output = o.output.unwrap_or(if std::io::stdout().is_terminal() {
        Output::Tui
    } else {
        Output::Plain
    });
    let names = hosts(&o);
    if names.is_empty() && output != Output::Tui {
        return Err("no hosts: name some, or enable a Probe Group".into());
    }
    let d = config::defaults::get();
    let probe = Probe {
        timeout: o
            .interval
            .min(Duration::from_millis(d.max_timeout_ms))
            .max(Duration::from_millis(200)),
        max_ttl: d.hop_trace.max_ttl,
        dns_name: d.dns_query_name.clone(),
        trace: o.view != View::Graph || output == Output::Tui,
    };
    let targets: Targets = Arc::new(Mutex::new(
        names
            .iter()
            .enumerate()
            .map(|(i, n)| Ok((i as u64, n.clone(), Kind::of(n, o.kind)?)))
            .collect::<Result<Vec<_>, String>>()?,
    ));
    let paused = Arc::new(AtomicBool::new(false));
    let rounds = start(targets.clone(), probe, o.interval, paused.clone());
    let hosts: Vec<(u64, Host)> = targets
        .lock()
        .unwrap()
        .iter()
        .map(|(i, n, k)| (*i, Host::new(n, *k)))
        .collect();
    match output {
        Output::Tui => tui::run(&o, hosts, targets, rounds, paused),
        Output::Plain => lines(&o, hosts, rounds, false),
        Output::Json => lines(&o, hosts, rounds, true),
    }
}

/// A line per reply, then, after `--count` rounds, a report like `mtr --report`.
fn lines(
    o: &Options,
    mut hosts: Vec<(u64, Host)>,
    rounds: mpsc::Receiver<Round>,
    json: bool,
) -> Result<(), String> {
    let started = model::now();
    let mut out = std::io::stdout().lock();
    let mut n = 0;
    while let Ok(round) = rounds.recv() {
        for (id, reply) in &round.replies {
            let Some((_, h)) = hosts.iter_mut().find(|(i, _)| i == id) else {
                continue;
            };
            h.record(round.at, o.window, reply);
            let at = started + round.at as u64;
            let line = if json {
                serde_json::json!({
                    "at": at,
                    "host": h.name,
                    "addr": h.addr.map(|a| a.to_string()),
                    "rdns": h.addr.and_then(probe::names::name),
                    "kind": h.kind.to_string(),
                    "rtt_ms": reply.rtt_ms,
                    "error": reply.error,
                })
                .to_string()
            } else {
                let what = match (&reply.error, reply.rtt_ms) {
                    (Some(e), _) => e.clone(),
                    (None, Some(v)) => format!("{v:.1} ms"),
                    (None, None) => "lost".into(),
                };
                format!(
                    "{}Z  {} ({}) {}  {what}",
                    format_args!(
                        "{:02}:{:02}:{:02}",
                        at % 86_400 / 3600,
                        at % 3600 / 60,
                        at % 60
                    ),
                    h.name,
                    h.addr.map_or("?".into(), |a| a.to_string()),
                    h.kind
                )
            };
            if writeln!(out, "{line}").is_err() {
                return Ok(()); // The reader went away, as `| head` does.
            }
        }
        let _ = out.flush();
        n += 1;
        if o.count.is_some_and(|c| n >= c) {
            break;
        }
    }
    let hosts: Vec<Host> = hosts.into_iter().map(|(_, h)| h).collect();
    let _ = if json {
        writeln!(out, "{}", report_json(&hosts, &o.columns))
    } else {
        write!(
            out,
            "\n{}",
            report(&hosts, &o.columns, o.view != View::Graph)
        )
    };
    Ok(())
}

/// mtr's report: a row per host and, with `hops`, a row per hop under it.
pub fn report(hosts: &[Host], columns: &[Column], hops: bool) -> String {
    let rows: Vec<(String, &stats::Stats)> = hosts
        .iter()
        .flat_map(|h| {
            let head = (format!("{} {}", h.label(), h.kind), &h.stats);
            let hop_rows = h.hops.iter().enumerate().map(|(i, hop)| {
                (
                    format!(
                        "  {:>2}. {}",
                        i + 1,
                        hop.addr.map_or("???".into(), stats::named)
                    ),
                    &hop.stats,
                )
            });
            std::iter::once(head).chain(hop_rows.filter(|_| hops))
        })
        .collect();
    let width = rows
        .iter()
        .map(|(l, _)| l.chars().count())
        .max()
        .unwrap_or(4)
        .max(4);
    let mut s = format!("{:<width$}", "Host");
    for c in columns {
        s += &format!(" {:>7}", c.title());
    }
    s += "\n";
    for (label, st) in rows {
        s += &format!("{label:<width$}");
        for c in columns {
            s += &format!(" {:>7}", c.cell(st));
        }
        s += "\n";
    }
    s
}

fn report_json(hosts: &[Host], columns: &[Column]) -> serde_json::Value {
    let figures = |st: &stats::Stats| {
        let mut m = serde_json::Map::new();
        for c in columns {
            let v = match c {
                Column::Loss => serde_json::json!(st.loss()),
                Column::Sent => serde_json::json!(st.sent),
                Column::Last => serde_json::json!(st.last),
                Column::Avg => serde_json::json!(st.avg()),
                Column::Best => serde_json::json!(st.best),
                Column::Worst => serde_json::json!(st.worst),
                Column::Jitter => serde_json::json!(st.jitter()),
            };
            m.insert(c.title().trim_end_matches('%').to_lowercase(), v);
        }
        serde_json::Value::Object(m)
    };
    serde_json::json!({
        "report": hosts.iter().map(|h| serde_json::json!({
            "host": h.name,
            "addr": h.addr.map(|a| a.to_string()),
            "rdns": h.addr.and_then(probe::names::name),
            "kind": h.kind.to_string(),
            "stats": figures(&h.stats),
            "hops": h.hops.iter().enumerate().map(|(i, hop)| serde_json::json!({
                "ttl": i + 1,
                "addr": hop.addr.map(|a| a.to_string()),
                "rdns": hop.addr.and_then(probe::names::name),
                "stats": figures(&hop.stats),
            })).collect::<Vec<_>>(),
        })).collect::<Vec<_>>()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &str) -> Result<Options, String> {
        parse_over(
            Options::default(),
            &s.split_whitespace().map(String::from).collect::<Vec<_>>(),
        )
    }

    #[test]
    fn parses_options() {
        let o = args("1.1.1.1 example.com --tcp 443 --view hops --columns loss,avg --interval 0.5 --window 120 --count 3 --json").unwrap();
        assert_eq!(o.hosts, ["1.1.1.1", "example.com"]);
        assert_eq!(o.kind, Kind::Tcp(443));
        assert_eq!(o.view, View::Hops);
        assert_eq!(o.columns, [Column::Loss, Column::Avg]);
        assert_eq!(o.interval, Duration::from_millis(500));
        assert_eq!(o.window, 120.0);
        assert_eq!(o.count, Some(3));
        assert_eq!(o.output, Some(Output::Json));
        let d = args("").unwrap();
        assert!(d.hosts.is_empty());
        assert_eq!((d.kind, d.view, d.output), (Kind::Icmp, View::Both, None));
        assert!(args("--tcp").is_err());
        assert!(args("--interval 0.01").is_err());
        assert!(args("--view table").is_err());
        assert!(args("--count 0").is_err());
        assert!(args("--frobnicate").is_err());
    }

    #[test]
    fn the_command_line_overrides_the_settings_which_override_the_defaults() {
        let s = config::PingSettings {
            targets: vec!["gateway".into(), "https://example.com".into()],
            interval: Some("500ms".into()),
            window: Some("2m".into()),
            view: None,
        };
        let o = settings(&s).unwrap();
        assert_eq!(o.hosts, ["gateway", "https://example.com"]);
        assert_eq!(o.interval, Duration::from_millis(500));
        assert_eq!(o.window, 120.0);
        assert_eq!(o.view, View::Both, "unset keeps the default");
        let a = |s: &str| s.split_whitespace().map(String::from).collect::<Vec<_>>();
        let o = parse_over(o, &a("1.1.1.1 --interval 2s")).unwrap();
        assert_eq!(
            o.hosts,
            ["1.1.1.1"],
            "named hosts replace the settings' targets"
        );
        assert_eq!(o.interval, Duration::from_secs(2));
        assert_eq!(o.window, 120.0);
        let bad = config::PingSettings {
            interval: Some("soon".into()),
            ..s
        };
        assert!(settings(&bad).is_err());
        assert_eq!(seconds("24h"), Some(86400.0));
        assert_eq!(seconds("0.5"), Some(0.5));
        assert_eq!(seconds("3d"), None);
    }

    #[test]
    fn the_report_lists_hosts_then_their_hops() {
        let mut h = Host::new("example.com", Kind::Icmp);
        h.record(
            0.0,
            60.0,
            &Reply {
                addr: Some("10.0.0.9".parse().unwrap()),
                rtt_ms: Some(20.0),
                path: Some(vec![
                    Some(("10.0.0.1".parse().unwrap(), Some(1.0), false)),
                    Some(("10.0.0.9".parse().unwrap(), Some(20.0), true)),
                ]),
                error: None,
            },
        );
        let r = report(std::slice::from_ref(&h), &[Column::Loss, Column::Avg], true);
        let lines: Vec<&str> = r.lines().collect();
        assert!(lines[0].starts_with("Host"), "{r}");
        assert!(lines[1].starts_with("example.com (10.0.0.9) icmp"), "{r}");
        assert!(lines[2].trim_start().starts_with("1. 10.0.0.1"), "{r}");
        assert!(lines[1].ends_with("0.0    20.0"), "{r}");
        assert_eq!(
            report(&[h.clone()], &[Column::Avg], false).lines().count(),
            2
        );
        let j = report_json(&[h], &[Column::Loss, Column::Avg]);
        assert_eq!(j["report"][0]["hops"][1]["stats"]["avg"], 20.0);
        assert_eq!(j["report"][0]["stats"]["loss"], 0.0);
    }
}
