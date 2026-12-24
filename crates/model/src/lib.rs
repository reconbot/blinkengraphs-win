use serde::{Deserialize, Serialize};
use std::net::IpAddr;

mod probe;
pub use probe::{
    DNS_QUERY_NAME, Family, Probe, SYSTEM_DNS_DOMAIN, Scheme, Target, random_system_name,
};

/// A Diagnostics member's role (spec `rules/probe-group.md`, Diagnostics). The order is role
/// order, which Verdict ties follow.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Role {
    Gateway,
    IcmpIp4,
    IcmpIp6,
    HttpsIp4,
    HttpsIp6,
    TraceIp4,
    TraceIp6,
    SystemDns,
    DirectDns,
    CaptivePortal,
    PublicIp4,
    PublicIp6,
    Cpu,
    Memory,
    Disk,
    Net,
}

impl Role {
    pub const ALL: [Role; 16] = [
        Role::Gateway,
        Role::IcmpIp4,
        Role::IcmpIp6,
        Role::HttpsIp4,
        Role::HttpsIp6,
        Role::TraceIp4,
        Role::TraceIp6,
        Role::SystemDns,
        Role::DirectDns,
        Role::CaptivePortal,
        Role::PublicIp4,
        Role::PublicIp6,
        Role::Cpu,
        Role::Memory,
        Role::Disk,
        Role::Net,
    ];

    /// The family the role fixes; `Auto` where it fixes none.
    pub fn family(self) -> Family {
        use Role::*;
        match self {
            IcmpIp4 | HttpsIp4 | TraceIp4 | PublicIp4 => Family::V4,
            IcmpIp6 | HttpsIp6 | TraceIp6 | PublicIp6 => Family::V6,
            _ => Family::Auto,
        }
    }

    /// The Verdict's Internet members (spec `rules/verdict.md`, Roles).
    pub fn is_internet(self) -> bool {
        matches!(
            self,
            Role::IcmpIp4 | Role::IcmpIp6 | Role::HttpsIp4 | Role::HttpsIp6
        )
    }

    pub fn label(self) -> &'static str {
        use Role::*;
        match self {
            Gateway => "Gateway",
            IcmpIp4 => "Internet ICMP, IPv4",
            IcmpIp6 => "Internet ICMP, IPv6",
            HttpsIp4 => "Internet HTTPS, IPv4",
            HttpsIp6 => "Internet HTTPS, IPv6",
            TraceIp4 => "Hop Trace, IPv4",
            TraceIp6 => "Hop Trace, IPv6",
            SystemDns => "System DNS",
            DirectDns => "Direct DNS",
            CaptivePortal => "Captive portal",
            PublicIp4 => "Public Address, IPv4",
            PublicIp6 => "Public Address, IPv6",
            Cpu => "CPU",
            Memory => "Memory",
            Disk => "Disk",
            Net => "Network traffic",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Section {
    Cpu,
    Memory,
    Network,
    Disk,
    Latency,
}

impl Section {
    pub const ALL: [Section; 5] = [
        Section::Cpu,
        Section::Memory,
        Section::Network,
        Section::Disk,
        Section::Latency,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Section::Cpu => "CPU",
            Section::Memory => "MEM",
            Section::Network => "NET",
            Section::Disk => "HD",
            Section::Latency => "PING",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Metric {
    /// The non-idle share of all logical CPUs (spec `CONTEXT.md`, Metric).
    #[serde(alias = "CpuTotal")]
    CpuBusy,
    MemCommit,
    MemPhysical,
    /// Bytes read from disk into memory per second.
    #[serde(alias = "MemHardFaults")]
    MemPageIns,
    NetDown,
    NetUp,
    NetErrors,
    /// The share of time the disks had a request in flight.
    #[serde(alias = "DiskActive")]
    DiskBusy,
    DiskRead,
    DiskWrite,
    DiskResponse,
    DiskQueue,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Percent,
    BytesPerSec,
    PerSec,
    Millis,
    Count,
}

impl Metric {
    pub const ALL: [Metric; 12] = [
        Metric::CpuBusy,
        Metric::MemCommit,
        Metric::MemPhysical,
        Metric::MemPageIns,
        Metric::NetDown,
        Metric::NetUp,
        Metric::NetErrors,
        Metric::DiskBusy,
        Metric::DiskRead,
        Metric::DiskWrite,
        Metric::DiskResponse,
        Metric::DiskQueue,
    ];

    pub fn section(self) -> Section {
        use Metric::*;
        match self {
            CpuBusy => Section::Cpu,
            MemCommit | MemPhysical | MemPageIns => Section::Memory,
            NetDown | NetUp | NetErrors => Section::Network,
            DiskBusy | DiskRead | DiskWrite | DiskResponse | DiskQueue => Section::Disk,
        }
    }

    pub fn label(self) -> &'static str {
        use Metric::*;
        match self {
            CpuBusy => "Busy",
            MemCommit => "Commit charge",
            MemPhysical => "Physical in use",
            MemPageIns => "Paging in",
            NetDown => "Download",
            NetUp => "Upload",
            NetErrors => "Errors + discards",
            DiskBusy => "Busy",
            DiskRead => "Read",
            DiskWrite => "Write",
            DiskResponse => "Response time",
            DiskQueue => "Queue length",
        }
    }

    /// Its name as a series of its Probe (spec `rules/history.md`, keys `<url>#<series>`).
    pub fn series(self) -> &'static str {
        use Metric::*;
        match self {
            CpuBusy | DiskBusy => "busy",
            MemCommit => "commit",
            MemPhysical => "physical",
            MemPageIns => "page_ins",
            NetDown => "down",
            NetUp => "up",
            NetErrors => "errors",
            DiskRead => "read",
            DiskWrite => "write",
            DiskResponse => "response_ms",
            DiskQueue => "queue",
        }
    }

    /// The Diagnostics Probe that yields it.
    pub fn url(self) -> &'static str {
        match self.section() {
            Section::Cpu => "cpu://",
            Section::Memory => "memory://",
            Section::Network => "net://auto",
            Section::Disk => "disk://all",
            Section::Latency => unreachable!("no Metric is in Latency"),
        }
    }

    pub fn unit(self) -> Unit {
        use Metric::*;
        match self {
            CpuBusy | MemCommit | MemPhysical | DiskBusy => Unit::Percent,
            NetDown | NetUp | DiskRead | DiskWrite | MemPageIns => Unit::BytesPerSec,
            NetErrors => Unit::PerSec,
            DiskResponse => Unit::Millis,
            DiskQueue => Unit::Count,
        }
    }
}

/// How a window of values is summed up into one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Aggregate {
    #[default]
    P50,
    P95,
    P99,
    Avg,
    Max,
}

impl Aggregate {
    pub const ALL: [Aggregate; 5] = [
        Aggregate::P50,
        Aggregate::P95,
        Aggregate::P99,
        Aggregate::Avg,
        Aggregate::Max,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Aggregate::P50 => "p50",
            Aggregate::P95 => "p95",
            Aggregate::P99 => "p99",
            Aggregate::Avg => "avg",
            Aggregate::Max => "max",
        }
    }
}

/// One series a Probe yields, named in its `graph` and `meter` options (spec `rules/probe.md`,
/// Options): a local Probe's Metric, `cores`, or a network Probe's latency or loss.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum Series {
    Latency,
    Loss,
    Metric(Metric),
    /// Each logical CPU's busy share, newest Round only: a Meter series History doesn't keep.
    Cores,
}

impl Series {
    pub fn label(self) -> &'static str {
        match self {
            Series::Metric(m) => m.label(),
            Series::Latency => "Latency",
            Series::Loss => "Loss",
            Series::Cores => "Per core",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Series::Metric(m) => m.series(),
            Series::Latency => "latency",
            Series::Loss => "loss",
            Series::Cores => "cores",
        }
    }

    pub fn metric(self) -> Option<Metric> {
        match self {
            Series::Metric(m) => Some(m),
            _ => None,
        }
    }

    /// Every series a Probe of `scheme` yields.
    pub fn of(scheme: &Scheme) -> Vec<Series> {
        let metrics = |sec: Section| {
            Metric::ALL
                .into_iter()
                .filter(|m| m.section() == sec)
                .map(Series::Metric)
                .collect()
        };
        match scheme {
            Scheme::Cpu => {
                let mut v: Vec<Series> = metrics(Section::Cpu);
                v.push(Series::Cores);
                v
            }
            Scheme::Memory => metrics(Section::Memory),
            Scheme::Disk => metrics(Section::Disk),
            Scheme::Net => metrics(Section::Network),
            Scheme::Public => vec![],
            _ => vec![Series::Latency, Series::Loss],
        }
    }

    /// The series named `name` on a Probe of `scheme`.
    pub fn named(scheme: &Scheme, name: &str) -> Option<Series> {
        Series::of(scheme).into_iter().find(|s| s.name() == name)
    }
}

impl From<Series> for String {
    fn from(s: Series) -> String {
        match s {
            Series::Metric(m) => format!("{}#{}", m.url(), m.series()),
            Series::Cores => "cpu://#cores".into(),
            other => other.name().into(),
        }
    }
}

impl TryFrom<String> for Series {
    type Error = String;
    fn try_from(s: String) -> Result<Self, String> {
        match s.as_str() {
            "latency" => Ok(Series::Latency),
            "loss" => Ok(Series::Loss),
            "cores" | "cpu://#cores" => Ok(Series::Cores),
            _ => Metric::ALL
                .into_iter()
                .find(|m| format!("{}#{}", m.url(), m.series()) == s || m.series() == s)
                .map(Series::Metric)
                .ok_or(format!("unknown series {s:?}")),
        }
    }
}

/// Values of every Metric at one instant. Rates are per second over the previous interval.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Sample {
    /// Unix seconds.
    pub at: u64,
    pub values: [f64; Metric::ALL.len()],
    pub per_core: Vec<f32>,
    /// Each physical disk, for the Verdict's disk rule (spec `rules/verdict.md`, Local rules).
    #[serde(default)]
    pub disks: Vec<Disk>,
    #[serde(default)]
    pub pressure: Pressure,
    /// Throughput of each Link's adapter (spec `docs/history-redesign.md`, Links).
    #[serde(default)]
    pub link_rates: Vec<LinkRate>,
}

/// One Link adapter's throughput over the Sample's interval, bytes/s.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LinkRate {
    /// The adapter's NET_LUID, as in its `LinkId`.
    pub luid: u64,
    pub down: f64,
    pub up: f64,
}

/// One physical disk's load.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Disk {
    /// Share of time with at least one request in flight, %.
    #[serde(rename = "DiskBusy")]
    pub busy: f64,
    /// Mean time per completed request, ms.
    #[serde(rename = "DiskResponse")]
    pub response_ms: f64,
}

/// The Memory Pressure level, as the OS judges it (spec `CONTEXT.md`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Pressure {
    #[default]
    Normal,
    Warn,
    Critical,
}

impl Pressure {
    /// Windows reports no level, so it is derived from commit charge: at 90% of the commit
    /// limit processes start failing to commit memory (spec `rules/verdict.md`). Linux reports
    /// none either, and counts RAM and swap in use instead (ADR 0052).
    pub fn from_commit(commit_pct: f64) -> Pressure {
        if commit_pct >= 90.0 {
            Pressure::Critical
        } else {
            Pressure::Normal
        }
    }
}

impl Sample {
    pub fn get(&self, m: Metric) -> f64 {
        self.values[m as usize]
    }

    pub fn set(&mut self, m: Metric, v: f64) {
        self.values[m as usize] = v;
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProcessRow {
    pub name: String,
    pub pid: u32,
    pub cpu_pct: f32,
    pub memory_bytes: u64,
    pub disk_bps: f64,
}

/// A Probe URL offered while typing one (issue #50).
#[derive(Clone, Debug, PartialEq)]
pub struct ProbePreset {
    pub name: &'static str,
    pub url: &'static str,
}

/// The presets that complete `typed`: case-insensitive prefix of the URL, its host, or the
/// name. An empty field offers all; a finished URL offers none. As blinkengraphs-ios does.
pub fn probe_presets(typed: &str) -> Vec<ProbePreset> {
    let q = typed.trim().to_lowercase();
    [
        ProbePreset {
            name: "Gateway",
            url: "icmp://gateway",
        },
        ProbePreset {
            name: "System DNS",
            url: "dns://system",
        },
    ]
    .into_iter()
    .filter(|p| {
        let host = p.url.split("://").nth(1).unwrap_or_default();
        q != p.url
            && q != host
            && (p.url.starts_with(&q)
                || host.starts_with(&q)
                || p.name.to_lowercase().starts_with(&q))
    })
    .collect()
}

/// Names a Link: its interface (the adapter's NET_LUID, which survives a restart) and its
/// Gateway, the IPv4 one, else the IPv6 one, else none, with the Gateway's MAC address when it
/// can be read (spec `rules/history.md`, Links). The MAC keeps apart two networks behind the
/// same Gateway address.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct LinkId {
    pub luid: u64,
    pub gateway: Option<std::net::IpAddr>,
    #[serde(default)]
    pub gateway_mac: Option<[u8; 6]>,
}

/// `{luid}@{gateway}/{mac}`, each part only when known.
impl std::fmt::Display for LinkId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:016x}", self.luid)?;
        if let Some(g) = self.gateway {
            write!(f, "@{g}")?;
        }
        if let Some(m) = self.gateway_mac {
            let hex: Vec<String> = m.iter().map(|b| format!("{b:02x}")).collect();
            write!(f, "/{}", hex.join("-"))?;
        }
        Ok(())
    }
}

impl std::str::FromStr for LinkId {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        let err = |e: &dyn std::fmt::Display| e.to_string();
        let (rest, gateway_mac) = match s.split_once('/') {
            Some((r, m)) => {
                let bytes: Vec<u8> = m
                    .split('-')
                    .map(|b| u8::from_str_radix(b, 16))
                    .collect::<Result<_, _>>()
                    .map_err(|e| err(&e))?;
                let mac: [u8; 6] = bytes.try_into().map_err(|_| format!("bad MAC {m:?}"))?;
                (r, Some(mac))
            }
            None => (s, None),
        };
        let (luid, gateway) = match rest.split_once('@') {
            Some((l, g)) => (l, Some(g.parse().map_err(|e| err(&e))?)),
            None => (rest, None),
        };
        Ok(LinkId {
            luid: u64::from_str_radix(luid, 16).map_err(|e| err(&e))?,
            gateway,
            gateway_mac,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LinkKind {
    Ethernet,
    WiFi,
    Vpn,
    /// Mobile broadband. It has no Gateway: its first hop is the carrier's router, not part of
    /// the user's network (spec `CONTEXT.md`, Gateway).
    Cellular,
    Other,
}

impl LinkKind {
    /// From the interface type Windows reports (`ipifcons.h`).
    /// https://learn.microsoft.com/windows/win32/api/iptypes/ns-iptypes-ip_adapter_addresses_lh
    pub fn from_if_type(if_type: u32) -> LinkKind {
        match if_type {
            6 => LinkKind::Ethernet,
            71 => LinkKind::WiFi,
            // PPP, tunnel, and the proprietary virtual type Wintun and WireGuard report
            // (research 07 §4).
            23 | 53 | 131 => LinkKind::Vpn,
            // IF_TYPE_WWANPP and IF_TYPE_WWANPP2: mobile broadband over GSM and CDMA.
            243 | 244 => LinkKind::Cellular,
            _ => LinkKind::Other,
        }
    }

    /// A NET_LUID carries the interface type in its top 16 bits.
    /// https://learn.microsoft.com/windows/win32/api/ifdef/ns-ifdef-net_luid_lh
    pub fn from_luid(luid: u64) -> LinkKind {
        LinkKind::from_if_type((luid >> 48) as u32)
    }
}

/// One adapter's current attachment to a network, and what it takes to send from it.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Link {
    pub id: LinkId,
    /// The adapter's name, such as "Wi-Fi".
    pub alias: String,
    pub kind: LinkKind,
    /// Interface indexes for IPv4 and IPv6; 0 where that version isn't enabled.
    pub index_v4: u32,
    pub index_v6: u32,
    /// The addresses Probes leave from, which pick the interface for ICMP.
    pub source_v4: Option<std::net::Ipv4Addr>,
    pub source_v6: Option<std::net::Ipv6Addr>,
    /// Whether this Link carries the default route.
    pub default_route: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProbeResult {
    pub probe: Probe,
    pub at: u64,
    /// `None` is a failure (spec `rules/probe-stats.md`).
    pub rtt_ms: Option<f32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HopResult {
    pub trace: Probe,
    pub at: u64,
    pub ttl: u8,
    pub addr: Option<IpAddr>,
    pub rtt_ms: Option<f32>,
    pub reached: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ProbeStat {
    pub loss: f32,
    pub rtt_ms: Option<f32>,
    /// 10th-percentile RTT over everything in RAM; what "normal" looks like.
    pub baseline_ms: Option<f32>,
    pub jitter_ms: Option<f32>,
}

/// This build's version: `BLINKENGRAPHS_VERSION` when the release workflow sets it, such as
/// `5.0.0` or `5.0.0-prerelease.123` (ADR 0027), else the crate's.
pub const VERSION: &str = match option_env!("BLINKENGRAPHS_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};

/// Unix time in fractional seconds, for Round and Pause bounds (spec `rules/history.md`).
pub fn now_f64() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// An RTT or RTT statistic for display: whole milliseconds, and "< 1 ms" for a reply recorded
/// as 0 (spec `rules/probe-stats.md`).
pub fn rtt_text(ms: f64) -> String {
    if ms < 0.5 {
        "< 1 ms".into()
    } else {
        format!("{ms:.0} ms")
    }
}

#[cfg(test)]
mod tests {
    use super::LinkKind;

    #[test]
    fn a_wwan_interface_is_a_cellular_link_and_so_is_its_luid() {
        assert_eq!(LinkKind::from_if_type(243), LinkKind::Cellular);
        assert_eq!(LinkKind::from_if_type(244), LinkKind::Cellular);
        assert_eq!(LinkKind::from_if_type(71), LinkKind::WiFi);
        assert_eq!(LinkKind::from_if_type(6), LinkKind::Ethernet);
        assert_eq!(LinkKind::from_if_type(53), LinkKind::Vpn);
        assert_eq!(LinkKind::from_luid(243 << 48 | 5 << 24), LinkKind::Cellular);
    }

    use super::*;

    #[test]
    fn typing_offers_the_preset_urls() {
        let names = |q: &str| -> Vec<&str> { probe_presets(q).iter().map(|p| p.name).collect() };
        assert_eq!(
            names(""),
            ["Gateway", "System DNS"],
            "an empty field offers both"
        );
        assert_eq!(names("gate"), ["Gateway"]);
        assert_eq!(names("GaTe"), ["Gateway"], "case doesn't matter");
        assert_eq!(names("icmp://g"), ["Gateway"]);
        assert_eq!(names("sys"), ["System DNS"]);
        assert_eq!(names("system d"), ["System DNS"], "matches the name too");
        assert!(
            names("icmp://gateway").is_empty(),
            "a finished URL offers none"
        );
        assert!(names("gateway").is_empty());
        assert!(names("1.1.1.1").is_empty());
        assert_eq!(probe_presets("gate")[0].url, "icmp://gateway");
    }
}

/// One row of a hop table as shown: the hop at an index, or a run of silent hops folded into
/// one (spec `rules/hop-trace.md`, Silent hops).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HopLine {
    Hop(usize),
    Silent { from: u8, to: u8 },
}

/// Folds each run of two or more consecutive silent hops, given each hop's TTL and whether it
/// is silent (no router has answered at it), in TTL order.
pub fn fold_silent_hops(hops: &[(u8, bool)]) -> Vec<HopLine> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < hops.len() {
        let mut j = i;
        while hops[i].1 && j + 1 < hops.len() && hops[j + 1].1 && hops[j + 1].0 == hops[j].0 + 1 {
            j += 1;
        }
        if j > i {
            out.push(HopLine::Silent {
                from: hops[i].0,
                to: hops[j].0,
            });
        } else {
            out.push(HopLine::Hop(i));
        }
        i = j + 1;
    }
    out
}

#[cfg(test)]
mod hop_line_tests {
    use super::*;

    /// The cases of spec `vectors/hop-display`, until the pinned spec carries them.
    #[test]
    fn runs_of_silent_hops_fold_and_a_lone_one_stays() {
        let s = |from, to| HopLine::Silent { from, to };
        let hops = |v: &[(u8, bool)]| fold_silent_hops(v);
        assert_eq!(
            hops(&[(1, false), (2, true), (3, true), (4, false), (5, false)]),
            [HopLine::Hop(0), s(2, 3), HopLine::Hop(3), HopLine::Hop(4)]
        );
        assert_eq!(
            hops(&[(1, false), (2, true), (3, false)]),
            [HopLine::Hop(0), HopLine::Hop(1), HopLine::Hop(2)]
        );
        let tail: Vec<(u8, bool)> = std::iter::once((1, false))
            .chain((2..=30).map(|t| (t, true)))
            .collect();
        assert_eq!(hops(&tail), [HopLine::Hop(0), s(2, 30)]);
        assert_eq!(
            hops(&[
                (1, true),
                (2, true),
                (3, false),
                (4, true),
                (5, false),
                (6, true),
                (7, true),
                (8, true)
            ]),
            [
                s(1, 2),
                HopLine::Hop(2),
                HopLine::Hop(3),
                HopLine::Hop(4),
                s(6, 8)
            ]
        );
    }
}
