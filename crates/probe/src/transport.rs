//! Where the Prober meets the network. The Ticker keeps the spec's rules (which Probes run,
//! absent versus lost, path memory); a Transport only sends and times.

use crate::net;
pub use crate::trace::Hop;
use model::{Family, Link, Target};
use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    time::Duration,
};

/// One ICMP echo's answer: the target's reply, or a router's Time Exceeded on a Hop Trace.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Echo {
    pub from: IpAddr,
    pub rtt: Duration,
    /// The target itself replied, rather than a router on the way.
    pub reached: bool,
    /// The IP Helper status, such as `IP_TTL_EXPIRED_TRANSIT`; see [`icmp_status`].
    pub status: u32,
    /// The TTL left on the answer as it arrived; IPv6 replies don't carry it.
    pub reply_ttl: Option<u8>,
}

/// An IP Helper ICMP status as the log names it.
/// https://learn.microsoft.com/windows/win32/api/ipexport/ns-ipexport-icmp_echo_reply
pub fn icmp_status(code: u32) -> String {
    match code {
        0 => "echo_reply",
        11002 => "dest_net_unreachable",
        11003 => "dest_host_unreachable",
        11004 => "dest_prot_unreachable",
        11005 => "dest_port_unreachable",
        11009 => "packet_too_big",
        11012 => "bad_route",
        11013 => "ttl_expired",
        11014 => "ttl_expired_reassembly",
        11015 => "param_problem",
        11016 => "source_quench",
        11018 => "bad_destination",
        11040 => "dest_unreachable",
        11041 => "time_exceeded",
        11045 => "dest_scope_mismatch",
        _ => return format!("status_{code}"),
    }
    .into()
}

/// A TCP connect that got an answer: the handshake completed, or the host reset it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TcpAnswer {
    pub rtt: Duration,
    /// The handshake completed; `false` is a reset, which still proves the host is up.
    pub open: bool,
}

/// A DNS response to the probe's query, whatever its response code.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DnsAnswer {
    pub rtt: Duration,
    /// RFC 1035 §4.1.1: 0 NOERROR, 2 SERVFAIL, 3 NXDOMAIN, 5 REFUSED.
    pub rcode: u8,
    pub answers: u16,
    pub truncated: bool,
}

/// An HTTP response's status line and how long each phase took.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HttpAnswer {
    pub rtt: Duration,
    pub status: u16,
    /// `1.1`, `2` or `3`.
    pub version: Option<String>,
    /// On Windows from WinHTTP's request times, on 1903 and later.
    pub timing: Option<HttpTiming>,
}

/// A plain-HTTP `GET`'s answer: what the Captive-portal member reads (spec `rules/verdict.md`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HttpGet {
    pub rtt: Duration,
    pub status: u16,
    pub body_bytes: u64,
}

/// Each phase of an HTTP request; `None` where it didn't happen, such as TLS for `http://`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HttpTiming {
    pub dns: Option<Duration>,
    pub connect: Option<Duration>,
    pub tls: Option<Duration>,
    pub request_sent: Option<Duration>,
    /// From the request being sent to the response headers arriving.
    pub first_byte: Option<Duration>,
}

/// What one send came to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sent<T> {
    Reply(T),
    /// Sent, and nothing came back in time.
    Lost,
    /// The OS refused to send it, as a firewall does: not a loss (spec `rules/probe-stats.md`).
    Denied,
    /// An HTTPS Probe's TLS handshake or certificate check failed: a failure, like `Lost`,
    /// with its own reason.
    Failed,
}

impl<T> Sent<T> {
    pub fn reply(self) -> Option<T> {
        match self {
            Sent::Reply(t) => Some(t),
            Sent::Lost | Sent::Denied | Sent::Failed => None,
        }
    }

    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> Sent<U> {
        match self {
            Sent::Reply(t) => Sent::Reply(f(t)),
            Sent::Lost => Sent::Lost,
            Sent::Denied => Sent::Denied,
            Sent::Failed => Sent::Failed,
        }
    }
}

pub trait Transport: Send + Sync + 'static {
    /// Whether the OS has a route for this IP version.
    fn family_up(&self, v6: bool) -> bool;
    /// Whether `via` routes `to`. A Probe goes out on a Link only if it does (spec
    /// `rules/probe-stats.md`), so a split-tunnel VPN measures only Targets inside it.
    fn routes(&self, via: &Link, to: IpAddr) -> bool;
    /// The address for a Target of `family`; `Target::Addr` needs no lookup.
    fn lookup(&self, target: &Target, family: Family) -> Option<IpAddr>;
    /// Each send below leaves from `via`'s interface, or wherever the OS routes it when `None`.
    fn tcp(&self, via: Option<&Link>, to: SocketAddr, timeout: Duration) -> Sent<TcpAnswer>;
    fn dns(
        &self,
        via: Option<&Link>,
        to: SocketAddr,
        timeout: Duration,
        name: &str,
    ) -> Sent<DnsAnswer>;
    /// Every `(destination, ttl)` echo at once. The whole answer is `None` where ICMP can't be
    /// sent at all, so those Probes are skipped.
    fn echo(
        &self,
        via: Option<&Link>,
        requests: &[(IpAddr, u8)],
        timeout: Duration,
    ) -> Option<Vec<Sent<Echo>>>;
    /// A whole `http://` or `https://` request on a fresh connection, timed to its response
    /// headers; any HTTP status is a reply. `Lost` where there is no HTTP client.
    fn http(&self, url: &crate::http::Url, timeout: Duration) -> Sent<HttpAnswer> {
        let _ = (url, timeout);
        Sent::Lost
    }
    /// A plain-HTTP `GET` of `url` sent to `to`, read until the server closes.
    fn get(
        &self,
        via: Option<&Link>,
        to: SocketAddr,
        url: &crate::http::Url,
        timeout: Duration,
    ) -> Sent<HttpGet> {
        let _ = (via, to, url, timeout);
        Sent::Lost
    }
    /// A TCP Hop Trace up to `max_ttl`, or `None` where it can't run (ADR 0006).
    fn tcp_trace(
        &self,
        via: Option<&Link>,
        to: Ipv4Addr,
        port: u16,
        max_ttl: u8,
        timeout: Duration,
    ) -> Option<Vec<Hop>>;
}

/// The OS adapter: IP Helper and sockets on Windows, rtnetlink and sockets on Linux; sockets
/// alone elsewhere, without ICMP.
pub struct SystemTransport {
    #[cfg(windows)]
    icmp: Option<crate::win::Icmp>,
}

// Derivable only where there is no ICMP handle to open.
#[cfg_attr(not(windows), allow(clippy::derivable_impls))]
impl Default for SystemTransport {
    fn default() -> Self {
        Self {
            #[cfg(windows)]
            icmp: crate::win::Icmp::new(),
        }
    }
}

impl Transport for SystemTransport {
    fn family_up(&self, v6: bool) -> bool {
        crate::family_up(v6)
    }

    fn routes(&self, via: &Link, to: IpAddr) -> bool {
        #[cfg(windows)]
        return crate::win::routes(via, to);
        #[cfg(target_os = "linux")]
        return crate::linux::routes(via, to);
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            let _ = (via, to);
            true
        }
    }

    fn lookup(&self, target: &Target, family: Family) -> Option<IpAddr> {
        crate::resolve::lookup(target, family)
    }

    fn tcp(&self, via: Option<&Link>, to: SocketAddr, timeout: Duration) -> Sent<TcpAnswer> {
        net::tcp(via, to, timeout)
    }

    fn get(
        &self,
        via: Option<&Link>,
        to: SocketAddr,
        url: &crate::http::Url,
        timeout: Duration,
    ) -> Sent<HttpGet> {
        crate::captive::get(via, to, url, timeout)
    }

    fn dns(
        &self,
        via: Option<&Link>,
        to: SocketAddr,
        timeout: Duration,
        name: &str,
    ) -> Sent<DnsAnswer> {
        net::dns(via, to, timeout, name)
    }

    fn echo(
        &self,
        via: Option<&Link>,
        requests: &[(IpAddr, u8)],
        timeout: Duration,
    ) -> Option<Vec<Sent<Echo>>> {
        #[cfg(windows)]
        return self.icmp.as_ref().map(|icmp| {
            icmp.batch(via, requests, timeout)
                .into_iter()
                .map(|r| {
                    r.map(|r| Echo {
                        from: r.from,
                        rtt: r.rtt,
                        reached: r.status == crate::win::IP_SUCCESS,
                        status: r.status,
                        reply_ttl: r.reply_ttl,
                    })
                })
                .collect()
        });
        #[cfg(target_os = "linux")]
        return crate::linux::echo(via, requests, timeout);
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            let _ = (via, requests, timeout);
            None
        }
    }

    #[cfg(windows)]
    fn http(&self, url: &crate::http::Url, timeout: Duration) -> Sent<HttpAnswer> {
        crate::win::http(url, timeout)
    }

    #[cfg(target_os = "linux")]
    fn http(&self, url: &crate::http::Url, timeout: Duration) -> Sent<HttpAnswer> {
        crate::linux::http(url, timeout)
    }

    fn tcp_trace(
        &self,
        via: Option<&Link>,
        to: Ipv4Addr,
        port: u16,
        max_ttl: u8,
        timeout: Duration,
    ) -> Option<Vec<Hop>> {
        #[cfg(windows)]
        return Some(crate::win::tcp_trace(via, to, port, max_ttl, timeout));
        #[cfg(target_os = "linux")]
        return Some(crate::linux::tcp_trace(via, to, port, max_ttl, timeout));
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            let _ = (via, to, port, max_ttl, timeout);
            None
        }
    }
}
