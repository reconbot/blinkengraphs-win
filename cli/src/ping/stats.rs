//! What `ping` keeps per host and per hop: mtr's columns, and the points gping graphs.

use std::{collections::VecDeque, net::IpAddr};

/// Running figures for one destination or hop. Jitter is the mean absolute difference
/// between consecutive replies, as mtr's "Javg".
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stats {
    pub sent: u64,
    pub lost: u64,
    pub last: Option<f32>,
    pub best: Option<f32>,
    pub worst: Option<f32>,
    sum: f64,
    jitter_sum: f64,
    jitter_n: u64,
}

impl Stats {
    pub fn add(&mut self, rtt_ms: Option<f32>) {
        self.sent += 1;
        let Some(v) = rtt_ms else {
            self.lost += 1;
            return;
        };
        if let Some(prev) = self.last {
            self.jitter_sum += f64::from((v - prev).abs());
            self.jitter_n += 1;
        }
        self.last = Some(v);
        self.best = Some(self.best.map_or(v, |b| b.min(v)));
        self.worst = Some(self.worst.map_or(v, |w| w.max(v)));
        self.sum += f64::from(v);
    }

    pub fn avg(&self) -> Option<f32> {
        let got = self.sent - self.lost;
        (got > 0).then(|| (self.sum / got as f64) as f32)
    }

    /// Lost share, 0 to 1; 0 before anything was sent.
    pub fn loss(&self) -> f32 {
        if self.sent == 0 {
            0.0
        } else {
            self.lost as f32 / self.sent as f32
        }
    }

    pub fn jitter(&self) -> Option<f32> {
        (self.jitter_n > 0).then(|| (self.jitter_sum / self.jitter_n as f64) as f32)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Column {
    Loss,
    Sent,
    Last,
    Avg,
    Best,
    Worst,
    Jitter,
}

impl Column {
    pub const ALL: [Column; 7] = [
        Column::Loss,
        Column::Sent,
        Column::Last,
        Column::Avg,
        Column::Best,
        Column::Worst,
        Column::Jitter,
    ];

    /// The sets `c` cycles through: everything, mtr's own, then the short one.
    pub const SETS: [&[Column]; 3] = [
        &Column::ALL,
        &[
            Column::Loss,
            Column::Sent,
            Column::Last,
            Column::Avg,
            Column::Best,
            Column::Worst,
        ],
        &[Column::Loss, Column::Avg, Column::Jitter],
    ];

    pub fn parse_list(s: &str) -> Result<Vec<Column>, String> {
        s.split(',')
            .map(|c| match c.trim() {
                "loss" => Ok(Column::Loss),
                "sent" => Ok(Column::Sent),
                "last" => Ok(Column::Last),
                "avg" => Ok(Column::Avg),
                "best" => Ok(Column::Best),
                "worst" => Ok(Column::Worst),
                "jitter" => Ok(Column::Jitter),
                other => Err(format!(
                    "{other}: columns are loss, sent, last, avg, best, worst, jitter"
                )),
            })
            .collect()
    }

    pub fn title(self) -> &'static str {
        match self {
            Column::Loss => "Loss%",
            Column::Sent => "Sent",
            Column::Last => "Last",
            Column::Avg => "Avg",
            Column::Best => "Best",
            Column::Worst => "Worst",
            Column::Jitter => "Jitter",
        }
    }

    pub fn cell(self, s: &Stats) -> String {
        let ms = |v: Option<f32>| v.map_or("–".into(), |v| format!("{v:.1}"));
        match self {
            Column::Loss => format!("{:.1}", s.loss() * 100.0),
            Column::Sent => s.sent.to_string(),
            Column::Last => ms(s.last),
            Column::Avg => ms(s.avg()),
            Column::Best => ms(s.best),
            Column::Worst => ms(s.worst),
            Column::Jitter => ms(s.jitter()),
        }
    }
}

/// How a host is measured.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Icmp,
    Tcp(u16),
    /// A query to a DNS server.
    Dns,
    /// A whole `http://` or `https://` request; the URL is the target as typed.
    Http,
}

impl Kind {
    /// What a target as typed asks for: a URI names its own kind, and a bare host or
    /// `gateway` is `default`.
    pub fn of(target: &str, default: Kind) -> Result<Kind, String> {
        let Some((scheme, rest)) = target.split_once("://") else {
            return Ok(default);
        };
        let bad = || {
            format!(
                "{target}: expected {scheme}://host{}",
                if scheme == "tcp" { ":port" } else { "" }
            )
        };
        match scheme {
            "icmp" => Ok(Kind::Icmp),
            "dns" => Ok(Kind::Dns),
            "tcp" => {
                let port = rest
                    .rsplit_once(':')
                    .and_then(|(_, p)| p.parse::<u16>().ok());
                port.filter(|p| *p > 0).map(Kind::Tcp).ok_or_else(bad)
            }
            "http" | "https" => probe::http::Url::parse(target)
                .map(|_| Kind::Http)
                .ok_or_else(bad),
            _ => Err(format!(
                "{target}: use icmp://, tcp://, dns://, http:// or https://"
            )),
        }
    }
}

/// The host part of a target as typed: what is looked up and named.
pub fn host_of(target: &str) -> String {
    if let Some(u) = probe::http::Url::parse(target) {
        return u.host;
    }
    let Some((_, rest)) = target.split_once("://") else {
        return target.to_string();
    };
    let rest = rest.split('/').next().unwrap_or(rest);
    if let Some(v6) = rest.strip_prefix('[') {
        return v6.split(']').next().unwrap_or(v6).to_string();
    }
    match rest.rsplit_once(':') {
        // One colon is a port; more is a bare IPv6 address.
        Some((h, _)) if !h.contains(':') => h.to_string(),
        _ => rest.to_string(),
    }
}

impl std::fmt::Display for Kind {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Kind::Icmp => write!(f, "icmp"),
            Kind::Tcp(p) => write!(f, "tcp {p}"),
            Kind::Dns => write!(f, "dns"),
            Kind::Http => write!(f, "http"),
        }
    }
}

/// One TTL's replies on the way to a host.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hop {
    pub addr: Option<IpAddr>,
    pub stats: Stats,
}

/// One TTL's answer on a traced path.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HopAnswer {
    pub from: IpAddr,
    pub rtt_ms: Option<f32>,
    /// The host itself answered, rather than a router on the way.
    pub reached: bool,
    /// The ICMP status, where the hop was an ICMP echo.
    pub status: Option<u32>,
    pub reply_ttl: Option<u8>,
}

impl HopAnswer {
    pub fn new(from: IpAddr, rtt_ms: Option<f32>, reached: bool) -> HopAnswer {
        HopAnswer {
            from,
            rtt_ms,
            reached,
            status: None,
            reply_ttl: None,
        }
    }
}

/// `None` where nothing came back for that TTL.
pub type PathHop = Option<HopAnswer>;

/// What the answer said, beyond its round trip, for the log.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Detail {
    #[default]
    None,
    /// Whoever answered the echo: the host, or a router reporting it unreachable.
    Icmp {
        from: IpAddr,
        rtt_ms: f32,
        status: u32,
        reply_ttl: Option<u8>,
    },
    Tcp {
        open: bool,
    },
    Dns(probe::DnsAnswer),
    Http(probe::HttpAnswer),
}

/// One round's answer for a host: its own reply, and the path if one was traced.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reply {
    pub addr: Option<IpAddr>,
    pub rtt_ms: Option<f32>,
    pub path: Option<Vec<PathHop>>,
    pub detail: Detail,
    /// The OS refused to send it, as a VPN's firewall does: no reply, and no loss.
    pub denied: bool,
    /// The target had no address, and why: nothing was sent.
    pub unresolved: Option<String>,
    /// Why nothing could be sent, such as no ICMP on this system.
    pub error: Option<String>,
}

/// The OS refused the send, as a VPN's firewall does to other adapters: nothing went out.
pub const NOT_SENT: &str = "not sent: refused by a firewall";

/// An address with its reverse DNS name when one has come back: `one.one.one.one (1.1.1.1)`.
pub fn named(addr: IpAddr) -> String {
    match probe::names::name(addr) {
        Some(n) => format!("{n} ({addr})"),
        None => addr.to_string(),
    }
}

/// One round of a host: when it was sent, its round trip, and each traced hop's.
#[derive(Clone, Debug, PartialEq)]
pub struct Point {
    /// Seconds since the Unix epoch.
    pub at: f64,
    /// `None` when lost.
    pub rtt_ms: Option<f32>,
    pub hops: Box<[Option<f32>]>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Host {
    /// As typed: `1.1.1.1`, `example.com`, `gateway`.
    pub name: String,
    pub kind: Kind,
    pub addr: Option<IpAddr>,
    pub stats: Stats,
    /// The rounds of the last `memory` seconds, oldest first.
    pub points: VecDeque<Point>,
    pub hops: Vec<Hop>,
    pub error: Option<String>,
}

impl Host {
    /// The name as given, then the address it reached; a bare address shows its reverse DNS.
    pub fn label(&self) -> String {
        match self.addr {
            None => format!("{} (?)", self.name),
            Some(a) if self.name.parse::<IpAddr>() == Ok(a) => named(a),
            Some(a) => format!("{} ({a})", self.name),
        }
    }

    pub fn new(name: &str, kind: Kind) -> Host {
        Host {
            name: name.to_string(),
            kind,
            addr: None,
            stats: Stats::default(),
            points: VecDeque::new(),
            hops: Vec::new(),
            error: None,
        }
    }

    /// Adds one round sent at `at`, in seconds since the Unix epoch, keeping points for
    /// `memory` seconds.
    pub fn record(&mut self, at: f64, memory: f64, r: &Reply) {
        if r.addr.is_some() {
            self.addr = r.addr;
        }
        self.error = match (&r.unresolved, r.denied) {
            (Some(why), _) if why.is_empty() => Some("unresolved".into()),
            (Some(why), _) => Some(format!("unresolved: {why}")),
            (None, true) => Some(NOT_SENT.into()),
            (None, false) => r.error.clone(),
        };
        if self.error.is_some() {
            return;
        }
        self.stats.add(r.rtt_ms);
        let path = r.path.as_deref().unwrap_or_default();
        // The path ends at the first TTL the host itself answered; later TTLs only repeat it.
        let len = path
            .iter()
            .position(|h| h.is_some_and(|h| h.reached))
            .map_or(path.len(), |i| i + 1);
        // Trailing silence past the last router that answered is no path at all.
        let len = path[..len]
            .iter()
            .rposition(Option::is_some)
            .map_or(0, |i| i + 1);
        if self.hops.len() < len {
            self.hops.resize(len, Hop::default());
        }
        for (hop, reply) in self.hops.iter_mut().zip(path).take(len) {
            if let Some(h) = reply {
                hop.addr = Some(h.from);
            }
            hop.stats.add(reply.and_then(|h| h.rtt_ms));
        }
        self.points.push_back(Point {
            at,
            rtt_ms: r.rtt_ms,
            hops: path[..len]
                .iter()
                .map(|h| h.and_then(|h| h.rtt_ms))
                .collect(),
        });
        while self.points.front().is_some_and(|p| p.at < at - memory) {
            self.points.pop_front();
        }
    }

    /// The figures for the rounds sent from `from` to `to`, in seconds since the Unix epoch:
    /// the host's, then each hop's.
    pub fn between(&self, from: f64, to: f64) -> (Stats, Vec<Stats>) {
        let mut host = Stats::default();
        let mut hops = vec![Stats::default(); self.hops.len()];
        for p in self.points.iter().filter(|p| p.at >= from && p.at <= to) {
            host.add(p.rtt_ms);
            for (s, v) in hops.iter_mut().zip(&p.hops) {
                s.add(*v);
            }
        }
        (host, hops)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_host_shows_its_name_then_the_address_it_reached() {
        let mut h = Host::new("example.com", Kind::Icmp);
        assert_eq!(h.label(), "example.com (?)");
        h.addr = Some("192.0.2.7".parse().unwrap());
        assert_eq!(h.label(), "example.com (192.0.2.7)");
        let mut ip = Host::new("192.0.2.8", Kind::Icmp);
        ip.addr = Some("192.0.2.8".parse().unwrap());
        assert_eq!(ip.label(), "192.0.2.8", "no reverse name has come back");
    }

    #[test]
    fn a_target_names_its_kind_and_host() {
        let k = |t| Kind::of(t, Kind::Icmp);
        assert_eq!(k("1.1.1.1"), Ok(Kind::Icmp));
        assert_eq!(k("gateway"), Ok(Kind::Icmp));
        assert_eq!(Kind::of("example.com", Kind::Dns), Ok(Kind::Dns));
        assert_eq!(k("tcp://example.com:443"), Ok(Kind::Tcp(443)));
        assert_eq!(k("dns://9.9.9.9"), Ok(Kind::Dns));
        assert_eq!(k("https://example.com/health"), Ok(Kind::Http));
        assert!(k("tcp://example.com").is_err());
        assert!(k("ftp://example.com").is_err());
        assert_eq!(host_of("https://example.com:8443/x"), "example.com");
        assert_eq!(host_of("tcp://[2606:4700::1111]:443"), "2606:4700::1111");
        assert_eq!(host_of("tcp://example.com:443"), "example.com");
        assert_eq!(host_of("dns://9.9.9.9"), "9.9.9.9");
        assert_eq!(host_of("icmp://2606:4700::1111"), "2606:4700::1111");
        assert_eq!(host_of("gateway"), "gateway");
    }

    use super::*;

    #[test]
    fn stats_follow_mtr() {
        let mut s = Stats::default();
        for v in [Some(10.0), None, Some(14.0), Some(12.0)] {
            s.add(v);
        }
        assert_eq!((s.sent, s.lost), (4, 1));
        assert_eq!(s.loss(), 0.25);
        assert_eq!(s.avg(), Some(12.0));
        assert_eq!(
            (s.best, s.worst, s.last),
            (Some(10.0), Some(14.0), Some(12.0))
        );
        assert_eq!(s.jitter(), Some(3.0));
        assert_eq!(Stats::default().loss(), 0.0);
        assert_eq!(Stats::default().avg(), None);
    }

    #[test]
    fn columns_parse_and_format() {
        assert_eq!(
            Column::parse_list("loss,avg, jitter"),
            Ok(vec![Column::Loss, Column::Avg, Column::Jitter])
        );
        assert!(Column::parse_list("loss,median").is_err());
        let mut s = Stats::default();
        s.add(None);
        assert_eq!(Column::Loss.cell(&s), "100.0");
        assert_eq!(Column::Avg.cell(&s), "–");
    }

    fn hop(n: u8, rtt: f32, reached: bool) -> PathHop {
        Some(HopAnswer::new(
            format!("10.0.0.{n}").parse().unwrap(),
            Some(rtt),
            reached,
        ))
    }

    #[test]
    fn the_path_stops_where_the_host_answered() {
        let mut h = Host::new("example.com", Kind::Icmp);
        let path = vec![
            hop(1, 1.0, false),
            None,
            hop(3, 9.0, true),
            hop(3, 9.0, true),
        ];
        h.record(
            0.0,
            60.0,
            &Reply {
                addr: Some("10.0.0.3".parse().unwrap()),
                rtt_ms: Some(9.0),
                path: Some(path),
                ..Default::default()
            },
        );
        assert_eq!(h.hops.len(), 3);
        assert_eq!(h.hops[1].stats.lost, 1);
        assert_eq!(h.hops[2].stats.last, Some(9.0));
        assert_eq!(h.stats.sent, 1);
    }

    #[test]
    fn silence_past_the_last_router_is_dropped_and_points_age_out() {
        let mut h = Host::new("x", Kind::Icmp);
        let silent = Reply {
            rtt_ms: None,
            path: Some(vec![hop(1, 1.0, false), None, None]),
            ..Default::default()
        };
        for t in 0..5 {
            h.record(t as f64 * 30.0, 60.0, &silent);
        }
        assert_eq!(h.hops.len(), 1);
        assert_eq!(h.points.len(), 3, "{:?}", h.points);
        assert_eq!(h.stats.loss(), 1.0);
    }

    #[test]
    fn a_window_sums_only_its_own_rounds() {
        let mut h = Host::new("x", Kind::Icmp);
        for (t, v) in [
            (0.0, Some(10.0)),
            (1.0, None),
            (2.0, Some(30.0)),
            (3.0, Some(40.0)),
        ] {
            let path = vec![
                hop(1, 1.0 + t as f32, false),
                hop(2, v.unwrap_or(0.0), true),
            ];
            h.record(
                t,
                60.0,
                &Reply {
                    rtt_ms: v,
                    path: Some(path),
                    ..Default::default()
                },
            );
        }
        let (host, hops) = h.between(1.0, 2.0);
        assert_eq!((host.sent, host.lost, host.avg()), (2, 1, Some(30.0)));
        assert_eq!(hops[0].avg(), Some(2.5));
        assert_eq!(hops[0].sent, 2);
        let (all, _) = h.between(0.0, 3.0);
        assert_eq!(all, h.stats);
    }

    #[test]
    fn an_error_records_nothing() {
        let mut h = Host::new("x", Kind::Icmp);
        h.record(
            0.0,
            60.0,
            &Reply {
                error: Some("no ICMP here".into()),
                ..Default::default()
            },
        );
        assert_eq!(h.stats.sent, 0);
        assert_eq!(h.error.as_deref(), Some("no ICMP here"));
    }
}
