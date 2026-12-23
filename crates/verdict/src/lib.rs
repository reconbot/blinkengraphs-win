use model::{Disk, Metric, Pressure, Probe, ProbeStat, Role};

mod episode;
pub mod path;
mod settle;
mod state;
pub use episode::{Episode, Episodes};
pub use settle::{Settler, Timing};
pub use state::{Machine, Run, State};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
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
    /// Nothing to judge yet; never a fault.
    Checking,
}

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum Severity {
    Ok,
    Warn,
    Crit,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Finding {
    /// The rule that gave it, which Settling tracks; `None` for All clear. Not in the vectors.
    #[serde(skip)]
    pub rule: Option<Rule>,
    pub domain: FaultDomain,
    pub severity: Severity,
    pub headline: String,
}

impl Finding {
    /// The severity to color it by; `None` for Paused and Checking, which judge nothing (spec
    /// `rules/verdict-state.md`).
    pub fn judged(&self) -> Option<Severity> {
        (!matches!(self.domain, FaultDomain::Paused | FaultDomain::Checking))
            .then_some(self.severity)
    }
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
    /// Whether the traffic goes through a VPN tunnel.
    pub via_vpn: bool,
    /// The OS reports a captive network.
    pub captive_portal: bool,
}

/// Each rule's id, in the spec's order, which breaks severity ties (spec `rules/verdict.md`,
/// Settling), or the state a Finding speaks for: the first three. A VPN headline keeps the id of
/// the rule it replaces.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "kebab-case")]
pub enum Rule {
    Offline,
    Resuming,
    Checking,
    GatewayUnreachable,
    LanUnstable,
    CaptivePortal,
    Ipv6Broken,
    Ipv4Broken,
    InternetUnreachable,
    IcmpFiltered,
    IspLoss,
    RemoteLoss,
    UploadSaturated,
    Dns,
    CpuPinned,
    MemoryExhausted,
    Paging,
    DiskSaturated,
}

impl Rule {
    /// Whether it judges this machine rather than the network (spec `rules/verdict.md`, Local
    /// rules).
    pub fn is_local(self) -> bool {
        self >= Rule::CpuPinned
    }
}

const LOSS_WARN: f32 = 0.05;
const LOSS_DOWN: f32 = 0.5;
const INFLATED: f32 = 3.0;

/// How a rule came out in the walk the Panel shows under the Verdict.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Checked, and nothing wrong.
    Passed,
    /// Not checked: an earlier rule decided, or what it needs wasn't measured.
    Skipped,
    /// Checked, and it gave a Finding.
    Fired,
}

/// One rule as the Verdict checked it, with the numbers it compared.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub outcome: Outcome,
    pub check: &'static str,
    pub detail: String,
    /// What the rule reads, for the Panel to draw under it.
    pub reads: Vec<Source>,
}

/// A series a rule reads.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    Probe(Probe),
    Metric(Metric),
}

/// The Findings and the rules walked to reach them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Verdict {
    pub findings: Vec<Finding>,
    pub walk: Vec<Step>,
}

#[derive(Default)]
struct Walk(Vec<Step>);

impl Walk {
    fn step(&mut self, outcome: Outcome, check: &'static str, detail: impl Into<String>) {
        self.0.push(Step {
            outcome,
            check,
            detail: detail.into(),
            reads: vec![],
        });
    }
    fn passed(&mut self, check: &'static str, detail: impl Into<String>) {
        self.step(Outcome::Passed, check, detail)
    }
    fn skipped(&mut self, check: &'static str, detail: impl Into<String>) {
        self.step(Outcome::Skipped, check, detail)
    }
    fn fired(&mut self, check: &'static str, detail: impl Into<String>) {
        self.step(Outcome::Fired, check, detail)
    }
    /// Passed or fired as `fired` says.
    fn checked(&mut self, fired: bool, check: &'static str, detail: impl Into<String>) {
        let o = if fired {
            Outcome::Fired
        } else {
            Outcome::Passed
        };
        self.step(o, check, detail)
    }
}

/// Most severe first; never empty.
pub fn diagnose(input: &Input) -> Vec<Finding> {
    explain(input).findings
}

/// The Findings, most severe first and never empty, with each rule as it was checked. They assume
/// a network path and measurements: `Machine` decides whether there is a network to judge.
pub fn explain(input: &Input) -> Verdict {
    let mut w = Walk::default();
    w.passed("Network connection", "the OS reports a usable path");
    let mut out = network(input, &mut w);
    out.extend(local(input, &mut w));
    if out.is_empty() {
        out.push(Finding {
            rule: None,
            domain: FaultDomain::Clear,
            severity: Severity::Ok,
            headline: "All clear".into(),
        });
    }
    out.sort_by_key(|f| std::cmp::Reverse(f.severity));
    let mut walk = w.0;
    for s in &mut walk {
        s.reads = reads(input, s.check);
    }
    Verdict {
        findings: out,
        walk,
    }
}

impl Verdict {
    /// The walk as the Panel shows it in `state`: how the state was reached, then the rules that
    /// were checked in it.
    pub fn walk_in(self, state: &State, evidence: bool) -> Vec<Step> {
        const LOCAL: [&str; 3] = ["CPU", "Memory", "Disk"];
        let because = |check, detail: String| Step {
            outcome: Outcome::Fired,
            check,
            detail,
            reads: vec![],
        };
        let mut walk = self.walk;
        let mut first = match state {
            State::Off => return vec![],
            State::Paused => {
                return vec![because(
                    "Measurements running",
                    "not measuring: in a Pause, or one just ended".into(),
                )];
            }
            State::Offline(headline) => vec![because("Network connection", headline.clone())],
            State::Checking if !evidence => vec![
                walk.remove(0),
                because(
                    "Results to judge",
                    "no Gateway or Internet Probe has a result yet".into(),
                ),
            ],
            State::Checking | State::Judged => return walk,
        };
        walk.retain(|s| LOCAL.contains(&s.check));
        first.extend(walk);
        first
    }
}

/// The series behind a rule, whether or not it was checked.
fn reads(input: &Input, check: &str) -> Vec<Source> {
    let probes = |f: &dyn Fn(Role) -> bool| -> Vec<Source> {
        input
            .members
            .iter()
            .filter(|m| f(m.role))
            .map(|m| Source::Probe(m.probe.clone()))
            .collect()
    };
    match check {
        "Gateway reachable" | "Local network steady" => probes(&|r| r == Role::Gateway),
        "No sign-in page" => probes(&|r| r == Role::CaptivePortal),
        "IPv4 and IPv6 both work"
        | "Internet reachable"
        | "Ping not filtered"
        | "ISP not losing packets"
        | "Every host answers" => probes(&Role::is_internet),
        "Upload not saturated" => vec![Source::Metric(Metric::NetUp)],
        "DNS answers" => probes(&|r| matches!(r, Role::SystemDns | Role::DirectDns)),
        "CPU" => vec![Source::Metric(Metric::CpuBusy)],
        "Memory" => vec![Source::Metric(Metric::MemPageIns)],
        "Disk" => vec![Source::Metric(Metric::DiskBusy)],
        _ => vec![],
    }
}

/// Loss as shown, a whole percent, so a fraction can't flip which Probe a headline names.
fn shown(loss: f32) -> u32 {
    (loss * 100.0).round() as u32
}

type M<'a> = &'a Member;

fn network(input: &Input, w: &mut Walk) -> Vec<Finding> {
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
    let gw_name = gateway
        .first()
        .map_or("gateway".to_string(), |m| m.probe.named());
    let lost = |m: M| format!("{} {}", m.probe.named(), pct(m.stat.loss));

    if gateway.is_empty() {
        w.skipped("Gateway reachable", "no Gateway measured");
        w.skipped("Local network steady", "no Gateway measured");
    } else {
        let down = gw_loss >= LOSS_DOWN && net_best >= LOSS_DOWN;
        w.checked(
            down,
            "Gateway reachable",
            format!(
                "{gw_name} {} lost, best Internet {}; both at 50% or more is a LAN fault",
                pct(gw_loss),
                pct(net_best)
            ),
        );
    }
    if !gateway.is_empty() && gw_loss >= LOSS_DOWN && net_best >= LOSS_DOWN {
        out.push(crit(
            Rule::GatewayUnreachable,
            FaultDomain::Lan,
            "Gateway unreachable: Wi-Fi or LAN problem".into(),
        ));
        return out;
    }
    if !gateway.is_empty() {
        w.checked(
            gw_loss >= LOSS_WARN,
            "Local network steady",
            format!("{gw_name} {} lost; 5% or more is unstable", pct(gw_loss)),
        );
    }
    if gw_loss >= LOSS_WARN {
        out.push(warn(
            Rule::LanUnstable,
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
    const SIGN_IN: &str = "No sign-in page";
    match input.captive {
        _ if input.captive_portal => w.fired(SIGN_IN, "Windows reports a captive network"),
        Some(c) => w.checked(
            portal,
            SIGN_IN,
            format!(
                "plain HTTP answered {} with {} bytes; 204 and 0 means none",
                c.http_status, c.body_bytes
            ),
        ),
        None => w.skipped(SIGN_IN, "not measured"),
    }
    if input.captive_portal || portal {
        out.push(warn(
            Rule::CaptivePortal,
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
    if v4.is_empty() || v6.is_empty() {
        w.skipped("IPv4 and IPv6 both work", "only one family measured");
    } else {
        let broken =
            (best(&v6) >= LOSS_DOWN && works(&v4)) || (best(&v4) >= LOSS_DOWN && works(&v6));
        w.checked(
            broken,
            "IPv4 and IPv6 both work",
            format!(
                "best IPv4 {}, best IPv6 {}; a family is broken at 50% while the other works",
                pct(best(&v4)),
                pct(best(&v6))
            ),
        );
    }
    if !v4.is_empty() && !v6.is_empty() {
        if best(&v6) >= LOSS_DOWN && works(&v4) {
            out.push(warn(
                Rule::Ipv6Broken,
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
                Rule::Ipv4Broken,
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

    const RULES: [&str; 5] = [
        "Internet reachable",
        "Ping not filtered",
        "ISP not losing packets",
        "Every host answers",
        "Upload not saturated",
    ];
    if internet.is_empty() {
        for r in RULES {
            w.skipped(r, "no Internet member measured");
        }
    }
    if !internet.is_empty() {
        let fired_at = |w: &mut Walk, n: usize| {
            for r in &RULES[n + 1..] {
                w.skipped(r, "an earlier rule decided");
            }
        };
        let best_m = internet
            .iter()
            .copied()
            .reduce(|a, b| if b.stat.loss < a.stat.loss { b } else { a })
            .expect("not empty");
        w.checked(
            net_best >= LOSS_DOWN,
            RULES[0],
            format!("best Internet {}; 50% or more is unreachable", lost(best_m)),
        );
        let icmp = |m: &&M| matches!(m.role, Role::IcmpIp4 | Role::IcmpIp6);
        let icmp_lost = internet
            .iter()
            .filter(icmp)
            .all(|m| m.stat.loss >= LOSS_DOWN);
        let tcp_ok = internet
            .iter()
            .any(|m| !icmp(&m) && m.stat.loss < LOSS_WARN);
        let any_icmp = internet.iter().any(|m| icmp(&m));
        let any_https = internet.iter().any(|m| !icmp(&m));
        // Without a measured Gateway (none found, or the OS denied local network access) the LAN can't be cleared.
        let gw = if gateway.is_empty() {
            ""
        } else {
            "Gateway OK, "
        };
        let icmp_detail = format!(
            "ICMP: {}; HTTPS: {}",
            names(internet.iter().copied().filter(|m| icmp(&m)), &lost),
            names(internet.iter().copied().filter(|m| !icmp(&m)), &lost)
        );
        if net_best >= LOSS_DOWN {
            fired_at(w, 0);
        } else if any_icmp && icmp_lost && tcp_ok {
            w.fired(RULES[1], icmp_detail);
            fired_at(w, 1);
        } else if any_icmp && any_https {
            w.passed(RULES[1], icmp_detail);
        } else {
            w.skipped(RULES[1], "only one of ICMP and HTTPS measured");
        }
        if net_best >= LOSS_DOWN && vpn {
            out.push(crit(
                Rule::InternetUnreachable,
                FaultDomain::Vpn,
                "Internet unreachable through VPN: VPN or its exit problem".into(),
            ));
        } else if net_best >= LOSS_DOWN {
            let headline = if gateway.is_empty() {
                "Internet unreachable, gateway not measured: ISP or WAN problem".into()
            } else {
                "Gateway OK, internet unreachable: ISP or WAN problem".into()
            };
            out.push(crit(Rule::InternetUnreachable, FaultDomain::Isp, headline));
        } else if any_icmp && icmp_lost && tcp_ok {
            out.push(if vpn {
                warn(
                    Rule::IcmpFiltered,
                    FaultDomain::Vpn,
                    "ICMP blocked; TCP gets through: VPN filters ping".into(),
                )
            } else {
                warn(
                    Rule::IcmpFiltered,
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
            let worst_says = format!("worst {}", lost(bad));
            w.checked(
                all_bad,
                RULES[2],
                format!("{worst_says}; every Internet member at 5% or more blames the ISP"),
            );
            if all_bad {
                fired_at(w, 2);
            }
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
                    rule: Some(Rule::IspLoss),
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
                w.fired(
                    RULES[3],
                    format!("{worst_says}; {} on another host is fine", lost(good)),
                );
                fired_at(w, 3);
                out.push(warn(
                    Rule::RemoteLoss,
                    FaultDomain::Remote,
                    format!(
                        "{} losing {}, {} fine: problem is on their side",
                        bad.probe.named(),
                        pct(bad.stat.loss),
                        good.probe.named()
                    ),
                ));
            } else {
                w.passed(
                    RULES[3],
                    format!("{worst_says}, but no member on another host is fine"),
                );
                fired_at(w, 3);
            }
        } else {
            w.passed(RULES[2], "every Internet member under 5% lost");
            w.passed(RULES[3], "every Internet member under 5% lost");
            match self_saturation(input, &internet) {
                Some(s) => {
                    w.fired(RULES[4], s.headline.clone());
                    out.push(s);
                }
                None if input.local.net_up.is_none() => w.skipped(RULES[4], "upload not measured"),
                None => w.passed(
                    RULES[4],
                    "no RTT above 3× its baseline while upload is near its peak",
                ),
            }
        }
    }

    let dns_bad = |m: M| m.stat.loss >= 0.3 || m.stat.rtt_ms.is_some_and(|r| r > 250.0);
    match role(Role::SystemDns) {
        None => w.skipped("DNS answers", "system DNS not measured"),
        Some(r) => w.checked(
            dns_bad(r),
            "DNS answers",
            format!(
                "{} {} lost, {}; bad at 30% lost or over 250 ms",
                r.probe.named(),
                pct(r.stat.loss),
                r.stat
                    .rtt_ms
                    .map_or("no reply".to_string(), |ms| format!("{ms:.0} ms"))
            ),
        ),
    }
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
            Rule::Dns,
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
            Rule::UploadSaturated,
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

fn local(input: &Input, w: &mut Walk) -> Vec<Finding> {
    let l = &input.local;
    match l.cpu_busy {
        Some(c) => w.checked(
            c >= 90.0,
            "CPU",
            format!("{c:.0}% busy; 90% or more is pinned"),
        ),
        None => w.skipped("CPU", "not measured"),
    }
    match l.memory {
        Some((p, page_ins)) => w.checked(
            p == Pressure::Critical || page_ins >= PAGE_INS_HEAVY,
            "Memory",
            format!("pressure {p:?}, paging in {}/s", bytes(page_ins)),
        ),
        None => w.skipped("Memory", "not measured"),
    }
    match &l.disks {
        Some(ds) => {
            let busiest = ds.iter().reduce(|a, b| if b.busy > a.busy { b } else { a });
            w.checked(
                ds.iter().any(|d| d.busy >= 90.0 && d.response_ms >= 50.0),
                "Disk",
                busiest.map_or("no disks".to_string(), |d| {
                    format!(
                        "busiest {:.0}% busy, {:.0} ms; saturated at 90% and 50 ms",
                        d.busy, d.response_ms
                    )
                }),
            )
        }
        None => w.skipped("Disk", "not measured"),
    }
    let mut out = Vec::new();
    if let Some(cpu) = l.cpu_busy.filter(|c| *c >= 90.0) {
        out.push(crit(
            Rule::CpuPinned,
            FaultDomain::LocalLoad,
            format!("CPU pinned at {cpu:.0}%"),
        ));
    }
    if let Some((pressure, page_ins)) = l.memory {
        if pressure == Pressure::Critical {
            out.push(crit(
                Rule::MemoryExhausted,
                FaultDomain::LocalLoad,
                "Memory nearly exhausted".into(),
            ));
        } else if page_ins >= PAGE_INS_HEAVY {
            out.push(warn(
                Rule::Paging,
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
            Rule::DiskSaturated,
            FaultDomain::LocalLoad,
            format!(
                "Disk saturated: {:.0}% busy, {:.0} ms response",
                d.busy, d.response_ms
            ),
        ));
    }
    out
}

/// Members as `url loss`, comma-separated, or "none".
fn names<'a>(ms: impl Iterator<Item = M<'a>>, lost: &dyn Fn(M) -> String) -> String {
    let v: Vec<String> = ms.map(lost).collect();
    if v.is_empty() {
        "none".into()
    } else {
        v.join(", ")
    }
}

fn crit(rule: Rule, domain: FaultDomain, headline: String) -> Finding {
    Finding {
        rule: Some(rule),
        domain,
        severity: Severity::Crit,
        headline,
    }
}

fn warn(rule: Rule, domain: FaultDomain, headline: String) -> Finding {
    Finding {
        rule: Some(rule),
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

#[cfg(test)]
mod tests {
    use super::*;

    fn member(role: Role, url: &str, loss: f32, rtt: f32) -> Member {
        Member {
            role,
            probe: url.parse().unwrap(),
            stat: ProbeStat {
                loss,
                rtt_ms: (loss < 1.0).then_some(rtt),
                baseline_ms: Some(rtt),
                jitter_ms: None,
            },
        }
    }

    #[test]
    fn the_walk_ends_at_the_rule_that_named_the_failing_https_member() {
        let members = [
            member(Role::Gateway, "icmp://gateway", 0.0, 2.0),
            member(Role::IcmpIp4, "icmp://1.1.1.1", 0.0, 8.0),
            member(Role::IcmpIp6, "icmp://[2606:4700:4700::1111]", 0.0, 8.0),
            member(Role::HttpsIp4, "https://1.1.1.1/", 0.0, 35.0),
            member(Role::HttpsIp6, "https://[2606:4700:4700::1111]/", 1.0, 35.0),
            member(Role::SystemDns, "dns://system", 0.0, 20.0),
        ];
        let input = Input {
            members: &members,
            local: Local::default(),
            captive: None,
            upload_peak_bps: 0.0,
            via_vpn: false,
            captive_portal: false,
        };
        let v = explain(&input);
        let fired: Vec<_> = v
            .walk
            .iter()
            .filter(|s| s.outcome == Outcome::Fired)
            .map(|s| s.check)
            .collect();
        assert_eq!(fired, ["Every host answers"]);
        let at = |c| v.walk.iter().find(|s| s.check == c).unwrap();
        assert!(
            at("Every host answers")
                .detail
                .contains("https://[2606:4700:4700::1111]/ 100%")
        );
        assert_eq!(at("Upload not saturated").outcome, Outcome::Skipped);
        assert_eq!(at("CPU").outcome, Outcome::Skipped);
        assert_eq!(v.findings, diagnose(&input));
        assert_eq!(at("No sign-in page").outcome, Outcome::Skipped);
        assert_eq!(at("Every host answers").reads.len(), 4);
        assert_eq!(
            at("CPU").reads,
            [Source::Metric(Metric::CpuBusy)],
            "a skipped rule still names what it reads"
        );
    }

    #[test]
    fn a_step_that_measured_nothing_is_skipped_not_passed() {
        let members = [member(Role::IcmpIp4, "icmp://1.1.1.1", 0.0, 8.0)];
        let v = explain(&Input {
            members: &members,
            local: Local::default(),
            captive: None,
            upload_peak_bps: 0.0,
            via_vpn: false,
            captive_portal: false,
        });
        let passed: Vec<_> = v
            .walk
            .iter()
            .filter(|s| s.outcome == Outcome::Passed)
            .map(|s| s.check)
            .collect();
        assert_eq!(
            passed,
            [
                "Network connection",
                "Internet reachable",
                "ISP not losing packets",
                "Every host answers"
            ]
        );
    }
}
