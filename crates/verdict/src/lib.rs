use model::{Disk, Pressure, Probe, ProbeStat, Role};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub enum FaultDomain {
    Clear,
    LocalLoad,
    Lan,
    Isp,
    Dns,
    Remote,
    IcmpFiltering,
    SelfSaturation,
    /// No usable network path at all: airplane mode, radios off, cable out.
    Offline,
    /// The VPN tunnel, or its exit, that the traffic goes through.
    Vpn,
    /// A sign-in page holds back the internet.
    CaptivePortal,
    /// Measurements resuming after a Pause; never a fault.
    Paused,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
pub enum Severity {
    Ok,
    Warn,
    Crit,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Finding {
    pub domain: FaultDomain,
    pub severity: Severity,
    pub headline: String,
}

/// A network Diagnostics member with stats (spec `rules/verdict.md`, Input).
#[derive(Clone, Debug, PartialEq)]
pub struct Member {
    pub role: Role,
    pub probe: Probe,
    pub stat: ProbeStat,
}

/// The `last` of the local members: each one's last successful read; `None` when absent.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Local {
    /// `cpu` `busy`, %.
    pub cpu_busy: Option<f64>,
    /// `memory` `pressure` and `page_ins` (B/s).
    pub memory: Option<(Pressure, f64)>,
    pub disks: Option<Vec<Disk>>,
    /// `net` `up`, B/s.
    pub net_up: Option<f64>,
}

/// The Captive-portal member's last successful result.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Captive {
    pub http_status: u16,
    pub body_bytes: u64,
}

pub struct Input<'a> {
    /// Network members in role order; absent when off or without stats.
    pub members: &'a [Member],
    pub local: Local,
    pub captive: Option<Captive>,
    /// Highest upload rate in the `net` member's History; stands in for the unknown link capacity.
    pub upload_peak_bps: f64,
    /// Whether the OS reports any usable network path.
    pub path_up: bool,
    /// The adapter Diagnostics' `via` names, when it is absent.
    pub via_missing: Option<String>,
    /// Whether the traffic goes through a VPN tunnel.
    pub via_vpn: bool,
    /// The OS reports a captive network.
    pub captive_portal: bool,
    /// Seconds since the last Pause ended; `None` when none has since launch.
    pub since_pause_s: Option<u64>,
    /// `defaults.json` `history.recent_window_s`.
    pub recent_window_s: u64,
}

const LOSS_WARN: f32 = 0.05;
const LOSS_DOWN: f32 = 0.5;
const INFLATED: f32 = 3.0;

/// Most severe first; never empty.
pub fn diagnose(input: &Input) -> Vec<Finding> {
    let offline = |headline: String| {
        vec![Finding {
            domain: FaultDomain::Offline,
            severity: Severity::Crit,
            headline,
        }]
    };
    let mut out = if !input.path_up {
        offline("No network connection".into())
    } else if let Some(a) = &input.via_missing {
        offline(format!("{a} not connected"))
    } else if resuming(input) {
        vec![Finding {
            domain: FaultDomain::Paused,
            severity: Severity::Ok,
            headline: "Resuming measurements".into(),
        }]
    } else {
        network(input)
    };
    out.extend(local(input));
    if out.is_empty() {
        out.push(Finding {
            domain: FaultDomain::Clear,
            severity: Severity::Ok,
            headline: "All clear".into(),
        });
    }
    out.sort_by_key(|f| std::cmp::Reverse(f.severity));
    out
}

/// Right after a Pause no Probe has stats yet; that is not a fault (spec `rules/verdict.md`, Resuming).
fn resuming(input: &Input) -> bool {
    let measured = input
        .members
        .iter()
        .any(|m| m.role == Role::Gateway || m.role.is_internet());
    !measured
        && input
            .since_pause_s
            .is_some_and(|s| s < input.recent_window_s)
}

/// Loss as shown, a whole percent, so a fraction can't flip which Probe a headline names.
fn shown(loss: f32) -> u32 {
    (loss * 100.0).round() as u32
}

type M<'a> = &'a Member;

fn network(input: &Input) -> Vec<Finding> {
    let reach = |m: &M| m.stat.baseline_ms.is_some() || m.stat.loss > 0.0;
    let gateway: Vec<M> = input
        .members
        .iter()
        .filter(|m| m.role == Role::Gateway)
        .filter(reach)
        .collect();
    let mut internet: Vec<M> = input
        .members
        .iter()
        .filter(|m| m.role.is_internet())
        .filter(reach)
        .collect();
    let role = |r: Role| input.members.iter().find(|m| m.role == r);
    let mut out = Vec::new();

    let worst = |ps: &[M]| ps.iter().map(|m| m.stat.loss).fold(0.0f32, f32::max);
    let best = |ps: &[M]| ps.iter().map(|m| m.stat.loss).fold(1.0f32, f32::min);
    let gw_loss = worst(&gateway);
    let mut net_best = best(&internet);

    if !gateway.is_empty() && gw_loss >= LOSS_DOWN && net_best >= LOSS_DOWN {
        out.push(crit(
            FaultDomain::Lan,
            "Gateway unreachable: Wi-Fi or LAN problem".into(),
        ));
        return out;
    }
    if gw_loss >= LOSS_WARN {
        out.push(warn(
            FaultDomain::Lan,
            format!("Local network unstable: gateway losing {}", pct(gw_loss)),
        ));
    }
    // Plain HTTP, which a portal can intercept; nothing else implies one (spec
    // `rules/verdict.md`, Captive portal signal).
    let portal = input
        .captive
        .is_some_and(|c| c.http_status != 204 || c.body_bytes != 0);
    // A portal explains Internet loss and hijacked DNS, so nothing after this would add anything.
    if input.captive_portal || portal {
        out.push(warn(
            FaultDomain::CaptivePortal,
            "Sign-in page is blocking the internet".into(),
        ));
        return out;
    }

    // Through a VPN, what would blame the ISP or ping filtering is the tunnel or its exit.
    let vpn = input.via_vpn;
    let blame = if vpn {
        FaultDomain::Vpn
    } else {
        FaultDomain::Isp
    };

    // One address family down while the other works: say so, then judge only the working one,
    // so a broken IPv6 path never reads as a remote host's problem.
    let family = |f: model::Family| -> Vec<M> {
        internet
            .iter()
            .copied()
            .filter(|m| m.role.family() == f)
            .collect()
    };
    let (v4, v6) = (family(model::Family::V4), family(model::Family::V6));
    let works = |ps: &[M]| ps.iter().any(|m| m.stat.loss < LOSS_WARN);
    if !v4.is_empty() && !v6.is_empty() {
        if best(&v6) >= LOSS_DOWN && works(&v4) {
            out.push(warn(
                blame,
                if vpn {
                    "IPv6 broken; IPv4 works: VPN has no IPv6 route"
                } else {
                    "IPv6 broken; IPv4 works: ISP or router IPv6 problem"
                }
                .into(),
            ));
            internet = v4;
        } else if best(&v4) >= LOSS_DOWN && works(&v6) {
            out.push(crit(
                blame,
                if vpn {
                    "IPv4 broken; IPv6 works: VPN has no IPv4 route"
                } else {
                    "IPv4 broken; IPv6 works: ISP or router IPv4 problem"
                }
                .into(),
            ));
            internet = v6;
        }
        net_best = best(&internet);
    }

    if !internet.is_empty() {
        let icmp = |m: &&M| matches!(m.role, Role::IcmpIp4 | Role::IcmpIp6);
        let icmp_lost = internet
            .iter()
            .filter(icmp)
            .all(|m| m.stat.loss >= LOSS_DOWN);
        let tcp_ok = internet
            .iter()
            .any(|m| !icmp(&m) && m.stat.loss < LOSS_WARN);
        let any_icmp = internet.iter().any(|m| icmp(&m));
        // Without a measured Gateway (none found, or the OS denied local network access) the LAN can't be cleared.
        let gw = if gateway.is_empty() {
            ""
        } else {
            "Gateway OK, "
        };
        if net_best >= LOSS_DOWN && vpn {
            out.push(crit(
                FaultDomain::Vpn,
                "Internet unreachable through VPN: VPN or its exit problem".into(),
            ));
        } else if net_best >= LOSS_DOWN {
            let headline = if gateway.is_empty() {
                "Internet unreachable, gateway not measured: ISP or WAN problem".into()
            } else {
                "Gateway OK, internet unreachable: ISP or WAN problem".into()
            };
            out.push(crit(FaultDomain::Isp, headline));
        } else if any_icmp && icmp_lost && tcp_ok {
            out.push(if vpn {
                warn(
                    FaultDomain::Vpn,
                    "ICMP blocked; TCP gets through: VPN filters ping".into(),
                )
            } else {
                warn(
                    FaultDomain::IcmpFiltering,
                    "ICMP blocked; TCP gets through: something filters ping".into(),
                )
            });
        } else if let Some(bad) = internet
            .iter()
            .filter(|m| m.stat.loss >= LOSS_WARN)
            // The first of equals wins: role order (spec `rules/verdict.md`).
            .reduce(|a, b| {
                if shown(b.stat.loss) > shown(a.stat.loss) {
                    b
                } else {
                    a
                }
            })
        {
            let all_bad = internet.iter().all(|m| m.stat.loss >= LOSS_WARN);
            if all_bad {
                let sev = if bad.stat.loss >= 0.2 {
                    Severity::Crit
                } else {
                    Severity::Warn
                };
                let headline = if vpn {
                    format!(
                        "{} losing {} through VPN: VPN or its exit problem",
                        bad.probe.named(),
                        pct(bad.stat.loss)
                    )
                } else {
                    format!(
                        "{gw}{} losing {}: ISP problem",
                        bad.probe.named(),
                        pct(bad.stat.loss)
                    )
                };
                out.push(Finding {
                    domain: blame,
                    severity: sev,
                    headline,
                });
            } else if let Some(good) = internet
                .iter()
                // Another host: a host whose HTTPS is fine while its ICMP is lost has no
                // problem of its own (spec `rules/verdict.md`, rule 6).
                .find(|m| m.stat.loss < LOSS_WARN && m.probe.target != bad.probe.target)
            {
                out.push(warn(
                    FaultDomain::Remote,
                    format!(
                        "{} losing {}, {} fine: problem is on their side",
                        bad.probe.named(),
                        pct(bad.stat.loss),
                        good.probe.named()
                    ),
                ));
            }
        } else if let Some(s) = self_saturation(input, &internet) {
            out.push(s);
        }
    }

    let dns_bad = |m: M| m.stat.loss >= 0.3 || m.stat.rtt_ms.is_some_and(|r| r > 250.0);
    if let Some(r) = role(Role::SystemDns).filter(|r| dns_bad(r)) {
        let what = match r.stat.rtt_ms {
            Some(ms) if r.stat.loss < 0.3 => format!("slow ({ms:.0} ms)"),
            _ => format!("losing {}", pct(r.stat.loss)),
        };
        let suffix = match role(Role::DirectDns).filter(|d| !dns_bad(d)) {
            Some(d) => format!("; {} answers fine", d.probe.named()),
            None => String::new(),
        };
        out.push(warn(
            FaultDomain::Dns,
            format!("Your DNS server is {what}{suffix}"),
        ));
    }
    out
}

fn self_saturation(input: &Input, internet: &[M]) -> Option<Finding> {
    let up = input.local.net_up?;
    let inflated = internet
        .iter()
        .filter_map(|m| Some((m.stat.rtt_ms?, m.stat.baseline_ms?)))
        .find(|(r, b)| *r > b * INFLATED && *r - *b > 30.0)?;
    (up > 1e6 && up >= input.upload_peak_bps * 0.8).then(|| {
        warn(
            FaultDomain::SelfSaturation,
            format!(
                "Upload saturated ({}/s): {:.0} ms vs {:.0} ms normal",
                bytes(up),
                inflated.0,
                inflated.1
            ),
        )
    })
}

/// Paging this fast means the machine is short of memory: 1000 pages/s of 4 KiB.
const PAGE_INS_HEAVY: f64 = 4_096_000.0;

fn local(input: &Input) -> Vec<Finding> {
    let l = &input.local;
    let mut out = Vec::new();
    if let Some(cpu) = l.cpu_busy.filter(|c| *c >= 90.0) {
        out.push(crit(
            FaultDomain::LocalLoad,
            format!("CPU pinned at {cpu:.0}%"),
        ));
    }
    if let Some((pressure, page_ins)) = l.memory {
        if pressure == Pressure::Critical {
            out.push(crit(
                FaultDomain::LocalLoad,
                "Memory nearly exhausted".into(),
            ));
        } else if page_ins >= PAGE_INS_HEAVY {
            out.push(warn(
                FaultDomain::LocalLoad,
                format!("Paging heavily: {}/s from disk", bytes(page_ins)),
            ));
        }
    }
    // The busiest saturated disk; the first listed on a tie.
    if let Some(d) = l
        .disks
        .iter()
        .flatten()
        .filter(|d| d.busy >= 90.0 && d.response_ms >= 50.0)
        .reduce(|a, b| if b.busy > a.busy { b } else { a })
    {
        out.push(warn(
            FaultDomain::LocalLoad,
            format!(
                "Disk saturated: {:.0}% busy, {:.0} ms response",
                d.busy, d.response_ms
            ),
        ));
    }
    out
}

fn crit(domain: FaultDomain, headline: String) -> Finding {
    Finding {
        domain,
        severity: Severity::Crit,
        headline,
    }
}

fn warn(domain: FaultDomain, headline: String) -> Finding {
    Finding {
        domain,
        severity: Severity::Warn,
        headline,
    }
}

fn pct(f: f32) -> String {
    format!("{}%", shown(f))
}

pub fn bytes(b: f64) -> String {
    match b {
        b if b >= 1e9 => format!("{:.1} GB", b / 1e9),
        b if b >= 1e6 => format!("{:.1} MB", b / 1e6),
        b if b >= 1e3 => format!("{:.0} KB", b / 1e3),
        b => format!("{b:.0} B"),
    }
}
