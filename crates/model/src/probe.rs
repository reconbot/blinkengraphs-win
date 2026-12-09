//! A Probe as a URL (spec `rules/probe.md`): its normalized text is its identity.

use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// The host a network Probe measures, or the item a local or `public` Probe names.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Target {
    Gateway,
    /// `dns://system`: the OS resolver, asked a random name (spec ADR 0004).
    SystemResolver,
    Addr(IpAddr),
    Name(String),
    /// `ip4`/`ip6` for `public`, a disk id or `all`, an adapter or `auto`, or empty.
    Item(String),
}

impl std::fmt::Display for Target {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Target::Gateway => f.write_str("gateway"),
            Target::SystemResolver => f.write_str("system"),
            Target::Addr(a) => write!(f, "{a}"),
            Target::Name(h) | Target::Item(h) => f.write_str(h),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Family {
    #[default]
    Auto,
    V4,
    V6,
}

impl Family {
    fn parse(s: &str) -> Option<Family> {
        match s {
            "auto" => Some(Family::Auto),
            "ip4" => Some(Family::V4),
            "ip6" => Some(Family::V6),
            _ => None,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Family::Auto => "auto",
            Family::V4 => "ip4",
            Family::V6 => "ip6",
        }
    }

    pub fn of(ip: IpAddr) -> Family {
        if ip.is_ipv6() { Family::V6 } else { Family::V4 }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Scheme {
    Icmp,
    Tcp(u16),
    /// `name` and `rtype` are `None` at their defaults.
    Dns {
        port: u16,
        name: Option<String>,
        rtype: Option<String>,
    },
    /// `port` is `None` at the scheme's default.
    Http {
        tls: bool,
        port: Option<u16>,
        path: String,
    },
    /// A Hop Trace; `tcp` is the port of a TCP trace, `None` for ICMP.
    Trace {
        tcp: Option<u16>,
    },
    Public,
    Cpu,
    Memory,
    Disk,
    Net,
}

impl Scheme {
    pub fn word(&self) -> &'static str {
        match self {
            Scheme::Icmp => "icmp",
            Scheme::Tcp(_) => "tcp",
            Scheme::Dns { .. } => "dns",
            Scheme::Http { tls: false, .. } => "http",
            Scheme::Http { tls: true, .. } => "https",
            Scheme::Trace { .. } => "trace",
            Scheme::Public => "public",
            Scheme::Cpu => "cpu",
            Scheme::Memory => "memory",
            Scheme::Disk => "disk",
            Scheme::Net => "net",
        }
    }

    /// `cpu`, `memory`, `disk` and `net` measure the machine.
    pub fn is_local(&self) -> bool {
        matches!(
            self,
            Scheme::Cpu | Scheme::Memory | Scheme::Disk | Scheme::Net
        )
    }

    /// The Section a Probe of this scheme belongs to (spec `rules/probe.md`, Options).
    pub fn section(&self) -> crate::Section {
        use crate::Section;
        match self {
            Scheme::Cpu => Section::Cpu,
            Scheme::Memory => Section::Memory,
            Scheme::Disk => Section::Disk,
            Scheme::Net | Scheme::Public => Section::Network,
            _ => Section::Latency,
        }
    }
}

/// One thing measured each Round, written as a URL (spec `rules/probe.md`).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Probe {
    pub scheme: Scheme,
    pub target: Target,
    /// `Auto` when the URL names none, or its IP literal fixes it.
    pub family: Family,
    /// The adapter it runs on; `None` follows the default route.
    pub via: Option<String>,
}

/// The name `dns://` Probes ask by default (spec `defaults.json` `dns_query_name`).
pub const DNS_QUERY_NAME: &str = "cloudflare.com";

/// The domain `dns://system` asks a fresh name under (spec `defaults.json` `system_dns_domain`).
pub const SYSTEM_DNS_DOMAIN: &str = "microsoft.com";

/// `<label>.<SYSTEM_DNS_DOMAIN>`, with 12 random `a`–`z`, `0`–`9`: a name no cache holds, so
/// the resolver must go upstream (spec `rules/probe.md`, ADR 0004).
pub fn random_system_name() -> String {
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    // RandomState is seeded from the OS once per process; the counter makes each name differ.
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u64(N.fetch_add(1, Ordering::Relaxed));
    let mut x = h.finish();
    let label: String = (0..12)
        .map(|_| {
            let c = b"abcdefghijklmnopqrstuvwxyz0123456789"[(x % 36) as usize];
            x /= 36;
            c as char
        })
        .collect();
    format!("{label}.{SYSTEM_DNS_DOMAIN}")
}

impl Probe {
    pub fn new(scheme: Scheme, target: Target) -> Self {
        Probe {
            scheme,
            target,
            family: Family::Auto,
            via: None,
        }
    }

    pub fn icmp(target: Target) -> Self {
        Probe::new(Scheme::Icmp, target)
    }

    pub fn tcp(target: Target, port: u16) -> Self {
        Probe::new(Scheme::Tcp(port), target)
    }

    pub fn dns(target: Target) -> Self {
        Probe::new(
            Scheme::Dns {
                port: 53,
                name: None,
                rtype: None,
            },
            target,
        )
    }

    pub fn https(target: Target) -> Self {
        Probe::new(
            Scheme::Http {
                tls: true,
                port: None,
                path: "/".into(),
            },
            target,
        )
    }

    pub fn trace(target: Target) -> Self {
        Probe::new(Scheme::Trace { tcp: None }, target)
    }

    pub fn is_local(&self) -> bool {
        self.scheme.is_local()
    }

    /// The family it sends over: its IP literal's, else its `family`.
    pub fn family(&self) -> Family {
        match (&self.scheme, &self.target) {
            (_, Target::Addr(ip)) => Family::of(*ip),
            (Scheme::Public, Target::Item(v)) if v == "ip6" => Family::V6,
            (Scheme::Public, _) => Family::V4,
            _ => self.family,
        }
    }

    /// The host as headlines and labels show it: no brackets.
    pub fn host(&self) -> String {
        self.target.to_string()
    }

    /// How a Verdict headline names it: its URL, without the `via` every Diagnostics member
    /// shares (spec `rules/verdict.md`, Roles).
    pub fn named(&self) -> String {
        self.with_via(None).to_string()
    }

    /// The port it connects to, for schemes that connect.
    pub fn port(&self) -> Option<u16> {
        match &self.scheme {
            Scheme::Tcp(p) => Some(*p),
            Scheme::Dns { port, .. } => Some(*port),
            Scheme::Http { tls, port, .. } => Some(port.unwrap_or(if *tls { 443 } else { 80 })),
            Scheme::Trace { tcp } => *tcp,
            _ => None,
        }
    }

    /// The name a `dns://` Probe asks this Round: a fresh one for `dns://system`.
    pub fn dns_query(&self) -> Option<String> {
        match &self.scheme {
            Scheme::Dns { .. } if self.target == Target::SystemResolver => {
                Some(random_system_name())
            }
            Scheme::Dns { name, .. } => Some(name.as_deref().unwrap_or(DNS_QUERY_NAME).into()),
            _ => None,
        }
    }

    /// This Probe with `via` set, as Diagnostics runs its members.
    pub fn with_via(&self, via: Option<&str>) -> Probe {
        let mut p = self.clone();
        if !p.is_local() {
            p.via = via.map(str::to_string);
        }
        p
    }

    /// Parses and normalizes `url` (spec `rules/probe.md`, Normalizing), with `dns_name` as
    /// the default `name` of `dns://` Probes.
    pub fn parse_with(url: &str, dns_name: &str) -> Result<Probe, String> {
        let url = url.trim();
        let (scheme, rest) = url
            .split_once("://")
            .ok_or_else(|| format!("{url:?} is not a Probe URL, such as icmp://1.1.1.1"))?;
        let scheme = scheme.to_ascii_lowercase();
        let (rest, query) = match rest.split_once('?') {
            Some((r, q)) => (r, Some(q)),
            None => (rest, None),
        };
        let (authority, path) = match rest.find('/') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, ""),
        };
        let http = matches!(scheme.as_str(), "http" | "https");
        if !http && !path.is_empty() && path != "/" {
            return Err(format!("{scheme}:// takes no path"));
        }
        let (host, port, bracketed) = split_authority(authority)?;
        let mut params: Vec<(String, String)> = Vec::new();
        for kv in query.unwrap_or("").split('&').filter(|s| !s.is_empty()) {
            let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
            let k = k.to_ascii_lowercase();
            if params.iter().any(|(x, _)| *x == k) {
                return Err(format!("{k} is given twice"));
            }
            params.push((k, v.to_string()));
        }
        let take = |params: &mut Vec<(String, String)>, k: &str| {
            params
                .iter()
                .position(|(x, _)| x == k)
                .map(|i| params.remove(i).1)
        };
        let no_port = |what: &str| match port {
            Some(_) => Err(format!("{what} takes no port")),
            None => Ok(()),
        };

        let local = matches!(scheme.as_str(), "cpu" | "memory" | "disk" | "net");
        let (scheme_v, target) = match scheme.as_str() {
            "cpu" | "memory" => {
                no_port(&scheme)?;
                if !host.is_empty() {
                    return Err(format!("{scheme}:// takes no host"));
                }
                let s = if scheme == "cpu" {
                    Scheme::Cpu
                } else {
                    Scheme::Memory
                };
                (s, Target::Item(String::new()))
            }
            "disk" | "net" => {
                no_port(&scheme)?;
                let (s, empty) = if scheme == "disk" {
                    (Scheme::Disk, "all")
                } else {
                    (Scheme::Net, "auto")
                };
                let item = if host.is_empty() { empty } else { host };
                (s, Target::Item(item.to_string()))
            }
            "public" => {
                no_port("public://")?;
                let v = host.to_ascii_lowercase();
                if v != "ip4" && v != "ip6" {
                    return Err("public:// is public://ip4 or public://ip6".into());
                }
                (Scheme::Public, Target::Item(v))
            }
            "icmp" | "tcp" | "dns" | "http" | "https" | "trace" => {
                let target = network_target(host, bracketed, scheme == "dns")?;
                let s = match scheme.as_str() {
                    "icmp" => {
                        no_port("icmp://")?;
                        Scheme::Icmp
                    }
                    "tcp" => Scheme::Tcp(port.ok_or("tcp:// needs a port: tcp://host:443")?),
                    "dns" => {
                        let name = take(&mut params, "name");
                        if name.is_some() && target == Target::SystemResolver {
                            return Err("dns://system asks a random name, so takes no name".into());
                        }
                        let name = name
                            .map(|n| n.to_ascii_lowercase())
                            .filter(|n| n != dns_name);
                        let rtype = take(&mut params, "type")
                            .map(|t| t.to_ascii_uppercase())
                            .filter(|t| t != "A");
                        Scheme::Dns {
                            port: port.unwrap_or(53),
                            name,
                            rtype,
                        }
                    }
                    "trace" => {
                        no_port("trace://")?;
                        let tcp = match take(&mut params, "proto").as_deref() {
                            None | Some("icmp") => None,
                            Some(p) => Some(
                                p.strip_prefix("tcp:")
                                    .and_then(|p| p.parse().ok())
                                    .ok_or_else(|| format!("proto={p}: use icmp or tcp:<port>"))?,
                            ),
                        };
                        Scheme::Trace { tcp }
                    }
                    _ => {
                        let tls = scheme == "https";
                        let default = if tls { 443 } else { 80 };
                        Scheme::Http {
                            tls,
                            port: port.filter(|p| *p != default),
                            path: if path.is_empty() {
                                "/".into()
                            } else {
                                path.into()
                            },
                        }
                    }
                };
                (s, target)
            }
            "udp" => return Err("udp:// is gone: use dns:// to test a UDP service".into()),
            _ => return Err(format!("unknown scheme {scheme}://")),
        };
        let mut probe = Probe::new(scheme_v, target);
        if let Scheme::Dns { port, .. } = &mut probe.scheme
            && *port == 0
        {
            return Err("port 0".into());
        }
        if !local {
            if let Some(v) = take(&mut params, "via") {
                probe.via = Some(v).filter(|v| !v.is_empty() && v != "auto");
            }
            if probe.scheme != Scheme::Public
                && let Some(f) = take(&mut params, "family")
            {
                let f = Family::parse(&f.to_ascii_lowercase())
                    .ok_or_else(|| format!("family={f}: use auto, ip4 or ip6"))?;
                match probe.target {
                    Target::Addr(ip) if f != Family::Auto && f != Family::of(ip) => {
                        return Err(format!("{ip} is not {}", f.word()));
                    }
                    Target::Addr(_) => {}
                    _ => probe.family = f,
                }
            }
        }
        if let Some((k, _)) = params.first() {
            return Err(format!("{scheme}:// takes no {k}="));
        }
        Ok(probe)
    }
}

/// `(host, port, bracketed)`.
fn split_authority(a: &str) -> Result<(&str, Option<u16>, bool), String> {
    let port = |p: &str| {
        p.parse::<u16>()
            .ok()
            .filter(|p| *p != 0)
            .ok_or_else(|| format!("bad port {p:?}"))
    };
    if let Some(r) = a.strip_prefix('[') {
        let (h, after) = r.split_once(']').ok_or("an unclosed [")?;
        return match after {
            "" => Ok((h, None, true)),
            _ => match after.strip_prefix(':') {
                Some(p) => Ok((h, Some(port(p)?), true)),
                None => Err(format!("{after:?} after ]")),
            },
        };
    }
    if a.matches(':').count() > 1 {
        return Err(format!("an IPv6 address goes in brackets: [{a}]"));
    }
    match a.split_once(':') {
        Some((h, p)) => Ok((h, Some(port(p)?), false)),
        None => Ok((a, None, false)),
    }
}

fn network_target(host: &str, bracketed: bool, dns: bool) -> Result<Target, String> {
    if bracketed {
        return host
            .parse::<Ipv6Addr>()
            .map(|a| Target::Addr(IpAddr::V6(a)))
            .map_err(|_| format!("[{host}] is not an IPv6 address"));
    }
    let host = host.to_ascii_lowercase();
    if host.is_empty() {
        return Err("no host".into());
    }
    if let Ok(a) = host.parse::<Ipv4Addr>() {
        return Ok(Target::Addr(IpAddr::V4(a)));
    }
    match host.as_str() {
        "gateway" => Ok(Target::Gateway),
        "system" if dns => Ok(Target::SystemResolver),
        "system" => Err("system is for dns:// only".into()),
        h if h
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.' || c == '_') =>
        {
            Ok(Target::Name(h.trim_end_matches('.').to_string()))
        }
        h => Err(format!("{h:?} is not a host")),
    }
}

impl std::fmt::Display for Probe {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}://", self.scheme.word())?;
        match &self.target {
            Target::Addr(IpAddr::V6(a)) => write!(f, "[{a}]")?,
            t => write!(f, "{t}")?,
        }
        let mut params: Vec<(&str, String)> = Vec::new();
        match &self.scheme {
            Scheme::Tcp(p) => write!(f, ":{p}")?,
            Scheme::Dns { port, name, rtype } => {
                if *port != 53 {
                    write!(f, ":{port}")?;
                }
                if let Some(n) = name {
                    params.push(("name", n.clone()));
                }
                if let Some(t) = rtype {
                    params.push(("type", t.clone()));
                }
            }
            Scheme::Http { port, path, .. } => {
                if let Some(p) = port {
                    write!(f, ":{p}")?;
                }
                f.write_str(path)?;
            }
            Scheme::Trace { tcp: Some(p) } => params.push(("proto", format!("tcp:{p}"))),
            _ => {}
        }
        if self.family != Family::Auto {
            params.push(("family", self.family.word().into()));
        }
        if let Some(v) = &self.via {
            params.push(("via", v.clone()));
        }
        params.sort();
        for (i, (k, v)) in params.iter().enumerate() {
            write!(f, "{}{k}={v}", if i == 0 { '?' } else { '&' })?;
        }
        Ok(())
    }
}

impl std::str::FromStr for Probe {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        Probe::parse_with(s, DNS_QUERY_NAME)
    }
}

impl Serialize for Probe {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Probe {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(s: &str) -> Result<String, String> {
        s.parse::<Probe>().map(|p| p.to_string())
    }

    #[test]
    fn system_dns_asks_a_fresh_name_each_round() {
        let p: Probe = "dns://system".parse().unwrap();
        let (a, b) = (p.dns_query().unwrap(), p.dns_query().unwrap());
        assert_ne!(a, b);
        let label = a.strip_suffix(".microsoft.com").unwrap();
        assert_eq!(label.len(), 12);
        assert!(
            label
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        );
        let named: Probe = "dns://1.1.1.1".parse().unwrap();
        assert_eq!(named.dns_query().as_deref(), Some(DNS_QUERY_NAME));
    }

    #[test]
    fn urls_normalize() {
        assert_eq!(n("ICMP://1.1.1.1/").unwrap(), "icmp://1.1.1.1");
        assert_eq!(
            n("icmp://example.com?via=Wi-Fi&family=ip6").unwrap(),
            "icmp://example.com?family=ip6&via=Wi-Fi"
        );
        assert_eq!(n("https://1.1.1.1:443").unwrap(), "https://1.1.1.1/");
        assert_eq!(
            n("dns://1.1.1.1?type=aaaa").unwrap(),
            "dns://1.1.1.1?type=AAAA"
        );
        assert!(n("icmp://1.1.1.1?family=ip6").is_err());
        assert!(n("tcp://1.1.1.1").is_err());
        assert_eq!(n("disk://").unwrap(), "disk://all");
        assert_eq!(n("cpu://").unwrap(), "cpu://");
    }
}
