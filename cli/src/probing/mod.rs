//! `blinkengraphs probe`: a live graph of each Probe's round trips, as gping draws, and the
//! hops to it, as mtr lists them. Each is a Probe URL (spec `rules/probe.md`). The command
//! line probes on its own; the tray needn't run.

pub mod log;
pub mod stats;
mod tui;

use probe::{Sent, Transport};
use stats::{Column, Detail, HopAnswer, Host, Kind, Reply};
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
    /// The log's records, as written to `--log` (ADR 0032).
    Records(log::Format),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    /// Probe URLs, canonical. Empty: the config's network Probes.
    pub hosts: Vec<String>,
    pub view: View,
    pub columns: Vec<Column>,
    pub interval: Duration,
    /// Seconds of graph.
    pub window: f64,
    /// Seconds of results kept in memory, and replayed from the log.
    pub memory: f64,
    /// A file to append every record to, after replaying it.
    pub log: Option<std::path::PathBuf>,
    /// The log's format, when not taken from its extension; also stdout's, when piped.
    pub log_format: Option<log::Format>,
    /// `None` chooses: the full-screen view at a console, records in a pipe.
    pub output: Option<Output>,
    /// Rounds before stopping; `None` runs until q or Ctrl+C.
    pub count: Option<u64>,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            hosts: Vec::new(),
            view: View::Both,
            columns: Column::ALL.to_vec(),
            interval: Duration::from_secs(1),
            window: 60.0,
            memory: 86_400.0,
            log: None,
            log_format: None,
            output: None,
            count: None,
        }
    }
}

/// Defaults, then `[cli.probe]` in config.toml, then the command line.
pub fn parse(args: &[String]) -> Result<Options, String> {
    let config = config::Config::read(&config::dir().join("config.toml"));
    let base =
        settings(&config.cli.probe).map_err(|e| format!("[cli.probe] in config.toml: {e}"))?;
    parse_over(base, args)
}

/// A Probe URL as given, in canonical form, and how it is measured. A bare host is
/// `icmp://host`. `trace://` reads as `icmp://`, since every host's path is traced anyway.
pub fn url(arg: &str) -> Result<(String, Kind), String> {
    let arg = arg.trim();
    let text = if arg.contains("://") {
        arg.to_string()
    } else if arg.contains(':') && !arg.starts_with('[') {
        format!("icmp://[{arg}]")
    } else {
        format!("icmp://{arg}")
    };
    let mut p: model::Probe = text.parse().map_err(|e| format!("{arg}: {e}"))?;
    // WinHTTP picks its own way out.
    if p.via.is_some() && matches!(p.scheme, model::Scheme::Http { .. }) {
        return Err(format!(
            "{arg}: an HTTP request goes where the system routes it; drop via="
        ));
    }
    let kind = match p.scheme {
        model::Scheme::Icmp => Kind::Icmp,
        model::Scheme::Trace { tcp: None } => {
            p.scheme = model::Scheme::Icmp;
            Kind::Icmp
        }
        model::Scheme::Trace { tcp: Some(port) } | model::Scheme::Tcp(port) => {
            p.scheme = model::Scheme::Tcp(port);
            Kind::Tcp(port)
        }
        model::Scheme::Dns { .. } => Kind::Dns,
        model::Scheme::Http { .. } => Kind::Http,
        _ => {
            return Err(format!(
                "{arg}: `probe` takes icmp://, tcp://, dns://, http:// and https:// URLs"
            ));
        }
    };
    Ok((p.to_string(), kind))
}

/// The settings, written as the flags they stand for so both read the same way.
fn settings(s: &config::ProbeSettings) -> Result<Options, String> {
    let mut args: Vec<String> = Vec::new();
    for (flag, v) in [
        ("--interval", &s.interval),
        ("--window", &s.window),
        ("--view", &s.view),
        ("--memory", &s.memory),
        ("--log", &s.log),
        ("--log-format", &s.log_format),
    ] {
        if let Some(v) = v {
            args.extend([flag.to_string(), v.clone()]);
        }
    }
    let mut o = parse_over(Options::default(), &args)?;
    o.hosts = s
        .probes
        .iter()
        .map(|u| url(u).map(|(u, _)| u))
        .collect::<Result<_, _>>()?;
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
            "--memory" => o.memory = secs(it.next(), a, 60.0)?,
            "--log" => o.log = Some(it.next().ok_or("--log needs a file")?.into()),
            "--log-format" => {
                o.log_format = Some(log::Format::parse(
                    it.next().ok_or("--log-format is csv or jsonl")?,
                )?)
            }
            "--plain" => o.output = Some(Output::Plain),
            "--json" => o.output = Some(Output::Records(log::Format::Jsonl)),
            "--count" | "-c" => {
                let n = it
                    .next()
                    .and_then(|n| n.parse::<u64>().ok())
                    .filter(|n| *n > 0);
                o.count = Some(n.ok_or("--count needs a number of rounds, 1 or more")?);
            }
            flag if flag.starts_with('-') => return Err(format!("unknown argument {flag}")),
            host => named.push(url(host)?.0),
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

/// A failure, with its reason (spec `rules/probe.md`, Results).
const TLS_FAILED: &str = "TLS handshake or certificate check failed";

/// The answer, if one came, and whether the OS refused to send.
fn outcome<T>(sent: Sent<T>) -> (Option<T>, bool) {
    match sent {
        Sent::Reply(t) => (Some(t), false),
        Sent::Lost | Sent::Failed => (None, false),
        Sent::Denied => (None, true),
    }
}

fn hop(e: Sent<probe::Echo>) -> stats::PathHop {
    e.reply().map(|e| HopAnswer {
        from: e.from,
        rtt_ms: Some(ms(e.rtt)),
        reached: e.reached,
        status: Some(e.status),
        reply_ttl: e.reply_ttl,
    })
}

/// One round to one host; `name` is its canonical URL, whose `via` names one of `links`.
pub fn probe_once(
    t: &dyn Transport,
    name: &str,
    kind: Kind,
    p: &Probe,
    links: &[model::Link],
) -> Reply {
    let Ok(url) = name.parse::<model::Probe>() else {
        return Reply {
            error: Some(format!("{name} isn't a Probe URL")),
            ..Default::default()
        };
    };
    let no_route = |why: String| Reply {
        no_route: Some(why),
        ..Default::default()
    };
    // An adapter that isn't up sends nothing, never another in its place (spec
    // `rules/probe.md`, `via`).
    let via = match &url.via {
        None => None,
        Some(alias) => match links.iter().find(|l| &l.alias == alias) {
            Some(l) => Some(l),
            None => return no_route(format!("{alias} is not connected")),
        },
    };
    let addr = match (&url.target, via) {
        (model::Target::Gateway, Some(l)) => l.id.gateway,
        _ => t.lookup(&url.target, url.family()),
    };
    let Some(addr) = addr else {
        let why = if url.target == model::Target::Gateway {
            "no gateway"
        } else {
            "no address"
        };
        return Reply {
            unresolved: Some(why.into()),
            ..Default::default()
        };
    };
    if let Some(l) = via.filter(|l| !t.routes(l, addr)) {
        return no_route(format!("{} has no route to it", l.alias));
    }
    let echo_path = |addr: IpAddr| -> Option<Vec<stats::PathHop>> {
        let reqs: Vec<(IpAddr, u8)> = (1..=p.max_ttl).map(|ttl| (addr, ttl)).collect();
        t.echo(via, &reqs, p.timeout)
            .map(|v| v.into_iter().map(hop).collect())
    };
    match kind {
        Kind::Icmp => {
            let mut reqs = vec![(addr, 128u8)];
            if p.trace {
                reqs.extend((1..=p.max_ttl).map(|ttl| (addr, ttl)));
            }
            let Some(echoes) = t.echo(via, &reqs, p.timeout) else {
                return Reply {
                    addr: Some(addr),
                    error: Some("ICMP isn't available here".into()),
                    ..Default::default()
                };
            };
            let (echo, denied) = outcome(echoes[0]);
            let path = p
                .trace
                .then(|| echoes[1..].iter().copied().map(hop).collect());
            Reply {
                addr: Some(addr),
                // An unreachable from a router answered, but the host didn't.
                rtt_ms: echo.filter(|e| e.reached).map(|e| ms(e.rtt)),
                path,
                detail: echo.map_or(Detail::None, |e| Detail::Icmp {
                    from: e.from,
                    rtt_ms: ms(e.rtt),
                    status: e.status,
                    reply_ttl: e.reply_ttl,
                }),
                denied,
                ..Default::default()
            }
        }
        Kind::Tcp(port) => {
            let (answer, denied) = outcome(t.tcp(via, SocketAddr::new(addr, port), p.timeout));
            let path = match addr {
                IpAddr::V4(v4) if p.trace => {
                    t.tcp_trace(via, v4, port, p.max_ttl, p.timeout)
                        .map(|hops| {
                            let mut path = vec![None; p.max_ttl as usize];
                            for h in hops {
                                if let (Some(a), Some(slot)) =
                                    (h.addr, path.get_mut(h.ttl.saturating_sub(1) as usize))
                                {
                                    *slot = Some(HopAnswer::new(a, h.rtt_ms, h.reached));
                                }
                            }
                            path
                        })
                }
                _ => None,
            };
            Reply {
                addr: Some(addr),
                rtt_ms: answer.map(|a| ms(a.rtt)),
                path,
                detail: answer.map_or(Detail::None, |a| Detail::Tcp { open: a.open }),
                denied,
                ..Default::default()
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
            let sent = t.http(&url, p.timeout);
            let failed = sent == Sent::Failed;
            let (answer, denied) = outcome(sent);
            Reply {
                addr: Some(addr),
                failure: failed.then(|| TLS_FAILED.into()),
                rtt_ms: answer.as_ref().map(|a| ms(a.rtt)),
                detail: answer.map_or(Detail::None, Detail::Http),
                path: if p.trace { echo_path(addr) } else { None },
                denied,
                ..Default::default()
            }
        }
        Kind::Dns => {
            let port = url.port().unwrap_or(53);
            let query = url
                .dns_query()
                .filter(|n| n != model::DNS_QUERY_NAME)
                .unwrap_or_else(|| p.dns_name.clone());
            let (answer, denied) =
                outcome(t.dns(via, SocketAddr::new(addr, port), p.timeout, &query));
            Reply {
                addr: Some(addr),
                rtt_ms: answer.map(|a| ms(a.rtt)),
                detail: answer.map_or(Detail::None, Detail::Dns),
                path: if p.trace { echo_path(addr) } else { None },
                denied,
                ..Default::default()
            }
        }
    }
}

/// The hosts being probed, which the full-screen view can add to and remove from.
pub type Targets = Arc<Mutex<Vec<(u64, String, Kind)>>>;

/// One round's replies, keyed by the id in [`Targets`], sent at `at` seconds since the Unix
/// epoch, and the records they make in the log.
pub struct Round {
    pub at: f64,
    pub replies: Vec<(u64, Reply)>,
    pub records: Vec<log::Record>,
}

/// Where the records go: a file, opened to append.
pub struct Sink {
    pub file: std::fs::File,
    pub format: log::Format,
}

fn epoch_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Probes every target each `interval`, in parallel, until the receiver goes away, appending
/// each round's records to `sink`. Records are built only for `sink`, or when `records` asks
/// for them in each [`Round`].
pub fn start(
    targets: Targets,
    probe: Probe,
    interval: Duration,
    paused: Arc<AtomicBool>,
    mut sink: Option<Sink>,
    records: bool,
) -> mpsc::Receiver<Round> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let t = probe::SystemTransport::default();
        let begin = Instant::now();
        let begin_ms = epoch_ms();
        let mut next = begin;
        let mut links = probe::links();
        let mut listed = begin;
        let cx = log::Context {
            dns_query: &probe.dns_name,
            rdns: &probe::names::name,
        };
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
                let at_ms = begin_ms + next.duration_since(begin).as_millis() as u64;
                let list = targets.lock().unwrap().clone();
                let replies: Vec<(u64, Reply)> = std::thread::scope(|s| {
                    let handles: Vec<_> = list
                        .iter()
                        .map(|(id, name, kind)| {
                            let (t, probe, links) = (&t, &probe, &links);
                            s.spawn(move || (*id, probe_once(t, name, *kind, probe, links)))
                        })
                        .collect();
                    handles.into_iter().filter_map(|h| h.join().ok()).collect()
                });
                let records: Vec<log::Record> = if records || sink.is_some() {
                    replies
                        .iter()
                        .filter_map(|(id, r)| {
                            let (_, name, kind) = list.iter().find(|(i, _, _)| i == id)?;
                            log::record(at_ms, name, *kind, r, &cx)
                        })
                        .collect()
                } else {
                    Vec::new()
                };
                if let Some(s) = &mut sink {
                    let text: String = records
                        .iter()
                        .map(|r| log::line(r, s.format) + "\n")
                        .collect();
                    // One write per round, so a crash leaves whole lines.
                    if let Err(e) = s.file.write_all(text.as_bytes()) {
                        eprintln!("blinkengraphs: the log stopped: {e}");
                        sink = None;
                    }
                }
                let round = Round {
                    at: at_ms as f64 / 1000.0,
                    replies,
                    records,
                };
                if tx.send(round).is_err() {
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

/// The Probes to run: those given, else the config's network Probes that `probe` can send.
fn hosts(o: &Options) -> Vec<String> {
    if !o.hosts.is_empty() {
        return o.hosts.clone();
    }
    let config = config::Config::read(&config::dir().join("config.toml"));
    let mut out: Vec<String> = Vec::new();
    for (_, row) in config.rows() {
        if let Ok((u, _)) = url(&row.url.to_string())
            && !out.contains(&u)
        {
            out.push(u);
        }
    }
    out
}

/// Replays an existing log into `hosts`, then opens it to append.
fn open_log(o: &Options, hosts: &mut [(u64, Host)]) -> Result<Option<Sink>, String> {
    let Some(path) = &o.log else {
        return Ok(None);
    };
    let format = log::Format::of(path, o.log_format)?;
    if let Ok(f) = std::fs::File::open(path) {
        let since = epoch_ms().saturating_sub((o.memory * 1000.0) as u64);
        let targets: Vec<String> = hosts
            .iter()
            .map(|(_, h)| log::target_url(&h.name, h.kind))
            .collect();
        // Only this run's targets within --memory are held; a long log is never read whole.
        let read = log::read(std::io::BufReader::new(f), format, |r| {
            targets.iter().any(|t| t == r.probe()) && r.at().ms >= since
        });
        if read.old_lines > 0 {
            eprintln!(
                "{}: {} lines in the log format before 8.0 aren't replayed",
                path.display(),
                read.old_lines
            );
        }
        let records = read.records;
        for ((_, h), target) in hosts.iter_mut().zip(&targets) {
            for (at, reply) in log::replay(&records, target, since) {
                h.record(at as f64 / 1000.0, o.memory, &reply);
            }
        }
    }
    Ok(Some(Sink {
        file: log::open(path, format)?,
        format,
    }))
}

pub fn run(o: Options) -> Result<(), String> {
    let output = o.output.unwrap_or(if std::io::stdout().is_terminal() {
        Output::Tui
    } else {
        Output::Records(o.log_format.unwrap_or(log::Format::Jsonl))
    });
    let names = hosts(&o);
    if names.is_empty() && output != Output::Tui {
        return Err("no Probes: name some, or turn on Diagnostics or a Probe Group".into());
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
            .map(|(i, n)| Ok((i as u64, n.clone(), url(n)?.1)))
            .collect::<Result<Vec<_>, String>>()?,
    ));
    let mut hosts: Vec<(u64, Host)> = targets
        .lock()
        .unwrap()
        .iter()
        .map(|(i, n, k)| (*i, Host::new(n, *k)))
        .collect();
    let sink = open_log(&o, &mut hosts)?;
    let paused = Arc::new(AtomicBool::new(false));
    let piped = matches!(output, Output::Records(_));
    let rounds = start(
        targets.clone(),
        probe,
        o.interval,
        paused.clone(),
        sink,
        piped,
    );
    match output {
        Output::Tui => tui::run(&o, hosts, targets, rounds, paused),
        Output::Plain => plain(&o, hosts, rounds),
        Output::Records(format) => records(&o, rounds, format),
    }
}

/// Each round's records, as the log has them; a CSV header first.
fn records(o: &Options, rounds: mpsc::Receiver<Round>, format: log::Format) -> Result<(), String> {
    let mut out = std::io::stdout().lock();
    if format == log::Format::Csv && writeln!(out, "{}", log::header()).is_err() {
        return Ok(());
    }
    let mut n = 0;
    while let Ok(round) = rounds.recv() {
        for r in &round.records {
            if writeln!(out, "{}", log::line(r, format)).is_err() {
                return Ok(()); // The reader went away, as `| head` does.
            }
        }
        let _ = out.flush();
        n += 1;
        if o.count.is_some_and(|c| n >= c) {
            break;
        }
    }
    Ok(())
}

/// A line per reply, then, after `--count` rounds, a report like `mtr --report`.
fn plain(
    o: &Options,
    mut hosts: Vec<(u64, Host)>,
    rounds: mpsc::Receiver<Round>,
) -> Result<(), String> {
    let mut out = std::io::stdout().lock();
    let mut n = 0;
    while let Ok(round) = rounds.recv() {
        for (id, reply) in &round.replies {
            let Some((_, h)) = hosts.iter_mut().find(|(i, _)| i == id) else {
                continue;
            };
            h.record(round.at, o.memory, reply);
            let at = round.at as u64;
            let what = match (&h.error, reply.rtt_ms) {
                (Some(e), _) => e.clone(),
                (None, Some(v)) => format!("{v:.1} ms"),
                (None, None) => "lost".into(),
            };
            let line = format!(
                "{}Z  {} {}  {what}",
                format_args!(
                    "{:02}:{:02}:{:02}",
                    at % 86_400 / 3600,
                    at % 3600 / 60,
                    at % 60
                ),
                h.label(),
                h.kind
            );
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
    let _ = write!(
        out,
        "\n{}",
        report(&hosts, &o.columns, o.view != View::Graph)
    );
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
        let o = args("1.1.1.1 TCP://Example.com:443 --view hops --columns loss,avg --interval 0.5 --window 120 --count 3 --json").unwrap();
        assert_eq!(o.hosts, ["icmp://1.1.1.1", "tcp://example.com:443"]);
        assert_eq!(o.view, View::Hops);
        assert_eq!(o.columns, [Column::Loss, Column::Avg]);
        assert_eq!(o.interval, Duration::from_millis(500));
        assert_eq!(o.window, 120.0);
        assert_eq!(o.count, Some(3));
        assert_eq!(o.output, Some(Output::Records(log::Format::Jsonl)));
        let d = args("").unwrap();
        assert!(d.hosts.is_empty());
        assert_eq!((d.view, d.output), (View::Both, None));
        assert!(args("--tcp 443").is_err(), "the URL names the kind");
        assert!(args("cpu://").is_err());
        assert_eq!(
            args("trace://1.1.1.1?via=Wi-Fi tcp://1.1.1.1:443?via=Wi-Fi")
                .unwrap()
                .hosts,
            ["icmp://1.1.1.1?via=Wi-Fi", "tcp://1.1.1.1:443?via=Wi-Fi"]
        );
        assert!(args("https://1.1.1.1?via=Wi-Fi").is_err());
        assert!(args("--interval 0.01").is_err());
        assert!(args("--view table").is_err());
        assert!(args("--count 0").is_err());
        assert!(args("--frobnicate").is_err());
        let l = args("--log probe.csv --log-format jsonl --memory 12h").unwrap();
        assert_eq!(l.log.as_deref(), Some(std::path::Path::new("probe.csv")));
        assert_eq!(l.log_format, Some(log::Format::Jsonl));
        assert_eq!(l.memory, 43_200.0);
        assert!(args("--log-format xml").is_err());
        assert_eq!(args("").unwrap().memory, 86_400.0, "a day by default");
    }

    #[test]
    fn a_probe_whose_adapter_is_not_up_sends_nothing() {
        let p = Probe {
            timeout: Duration::from_millis(1),
            max_ttl: 1,
            dns_name: String::new(),
            trace: true,
        };
        let t = probe::SystemTransport::default();
        let name = "icmp://1.1.1.1?via=Ethernet";
        let r = probe_once(&t, name, Kind::Icmp, &p, &[]);
        assert_eq!(r.no_route.as_deref(), Some("Ethernet is not connected"));
        assert_eq!((r.addr, r.path), (None, None));
    }

    #[test]
    fn the_command_line_overrides_the_settings_which_override_the_defaults() {
        let s = config::ProbeSettings {
            probes: vec!["gateway".into(), "https://example.com".into()],
            interval: Some("500ms".into()),
            window: Some("2m".into()),
            memory: Some("1h".into()),
            ..Default::default()
        };
        let o = settings(&s).unwrap();
        assert_eq!(o.hosts, ["icmp://gateway", "https://example.com/"]);
        assert_eq!(o.interval, Duration::from_millis(500));
        assert_eq!(o.window, 120.0);
        assert_eq!(o.view, View::Both, "unset keeps the default");
        assert_eq!(o.memory, 3600.0);
        let a = |s: &str| s.split_whitespace().map(String::from).collect::<Vec<_>>();
        let o = parse_over(o, &a("1.1.1.1 --interval 2s")).unwrap();
        assert_eq!(
            o.hosts,
            ["icmp://1.1.1.1"],
            "named Probes replace the settings'"
        );
        assert_eq!(o.interval, Duration::from_secs(2));
        assert_eq!(o.window, 120.0);
        let bad = config::ProbeSettings {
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
                    Some(HopAnswer::new(
                        "10.0.0.1".parse().unwrap(),
                        Some(1.0),
                        false,
                    )),
                    Some(HopAnswer::new(
                        "10.0.0.9".parse().unwrap(),
                        Some(20.0),
                        true,
                    )),
                ]),
                ..Default::default()
            },
        );
        let r = report(std::slice::from_ref(&h), &[Column::Loss, Column::Avg], true);
        let lines: Vec<&str> = r.lines().collect();
        assert!(lines[0].starts_with("Host"), "{r}");
        assert!(lines[1].starts_with("example.com (10.0.0.9) icmp"), "{r}");
        assert!(lines[2].trim_start().starts_with("1. 10.0.0.1"), "{r}");
        assert!(lines[1].ends_with("0.0    20.0"), "{r}");
        assert_eq!(report(&[h], &[Column::Avg], false).lines().count(), 2);
    }

    #[test]
    fn a_probe_is_a_url_and_a_bare_host_is_icmp() {
        let k = |a: &str| url(a).unwrap();
        assert_eq!(k("example.com"), ("icmp://example.com".into(), Kind::Icmp));
        assert_eq!(
            k("2606:4700::1111"),
            ("icmp://[2606:4700::1111]".into(), Kind::Icmp)
        );
        assert_eq!(k("gateway"), ("icmp://gateway".into(), Kind::Icmp));
        assert_eq!(k("trace://1.1.1.1"), ("icmp://1.1.1.1".into(), Kind::Icmp));
        assert_eq!(k("dns://1.1.1.1:53"), ("dns://1.1.1.1".into(), Kind::Dns));
        assert_eq!(k("dns://system"), ("dns://system".into(), Kind::Dns));
        assert_eq!(
            k("https://Example.com"),
            ("https://example.com/".into(), Kind::Http)
        );
        assert!(url("tcp://example.com").is_err(), "tcp needs a port");
        assert!(url("public://ip4").is_err());
    }
}
