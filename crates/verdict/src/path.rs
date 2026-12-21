//! The Path (spec rules/path.md): this PC, the Gateway, the ISP and the target in one line, each
//! stop in the color of its loss, so where the loss starts shows where the fault is.

use crate::Severity;
use std::net::IpAddr;

/// A Probe's latency and loss, as its stats give them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stat {
    pub rtt_ms: Option<f32>,
    pub loss: f32,
}

/// One row of a hop table, as far as the Path reads it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hop {
    pub ttl: u8,
    pub addr: Option<IpAddr>,
    pub loss: f32,
    pub avg_ms: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Device,
    Gateway,
    Isp,
    Target,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stop {
    pub kind: Kind,
    /// `None` for the device, which has no measurement of its own.
    pub stat: Option<Stat>,
    pub severity: Severity,
    /// The ISP stop's hop.
    pub hop: Option<Hop>,
}

/// The stops, in order; one without its input is left out.
pub fn stops(gateway: Option<Stat>, target: Stat, hops: Option<&[Hop]>) -> Vec<Stop> {
    let stop = |kind, stat: Stat, hop| Stop {
        kind,
        stat: Some(stat),
        severity: severity(stat.loss),
        hop,
    };
    let mut out = vec![Stop {
        kind: Kind::Device,
        stat: None,
        severity: Severity::Ok,
        hop: None,
    }];
    out.extend(gateway.map(|g| stop(Kind::Gateway, g, None)));
    let losing = target.loss > 0.0;
    if let Some(h) = hops.and_then(|h| isp_hop(h, losing)) {
        // Loss at a middle hop that the target doesn't share is the router rate-limiting
        // replies to traces, not loss on the path (RFC 4443 §2.4(f) allows it).
        let loss = if losing { h.loss } else { 0.0 };
        out.push(stop(
            Kind::Isp,
            Stat {
                rtt_ms: h.avg_ms,
                loss,
            },
            Some(h),
        ));
    }
    out.push(stop(Kind::Target, target, None));
    out
}

pub fn severity(loss: f32) -> Severity {
    if loss >= 0.2 {
        Severity::Crit
    } else if loss > 0.0 {
        Severity::Warn
    } else {
        Severity::Ok
    }
}

/// The first hop past the home network, short of the table's last row (the host, or the
/// farthest TTL tried): the first with a public address, or a CGNAT one, which the ISP runs.
/// While the target loses, the first from there on that loses too, so the stop shows where the
/// loss starts, as the Verdict's "ISP problem" says, rather than a clean edge router ahead of it.
pub fn isp_hop(hops: &[Hop], target_losing: bool) -> Option<Hop> {
    let candidates = &hops[..hops.len().saturating_sub(1)];
    let first = candidates.iter().position(|h| match h.addr {
        Some(IpAddr::V4(a)) => !(a.is_private() || a.is_link_local() || a.is_loopback()),
        Some(IpAddr::V6(a)) => {
            !(a.is_unique_local() || a.is_unicast_link_local() || a.is_loopback())
        }
        None => false,
    })?;
    let lossy = target_losing
        .then(|| candidates[first..].iter().find(|h| h.loss > 0.0))
        .flatten();
    lossy.or(candidates.get(first)).copied()
}
