//! The Network View (spec `rules/network-view.md`): the network alone, in a window of its own,
//! laid out as the iOS app is. The Panel stays the quick glance (ADR 0047).

use crate::*;
use model::{Scheme, Target};
use std::net::IpAddr;
use verdict::FaultDomain;

/// The spec release this build implements, for the report.
const SPEC: &str = include_str!("../../../spec/.release-please-manifest.json");

pub struct NetworkView {
    /// Holds the range, the picked Link and Compare networks, and draws the cards the Panel shares.
    panel: Panel,
    /// When a report was last copied, to say so for a moment.
    copied: Option<(f64, bool)>,
}

impl Default for NetworkView {
    fn default() -> Self {
        Self {
            panel: Panel {
                tab: Tab::Network,
                range: Range::Min15,
                ..Panel::default()
            },
            copied: None,
        }
    }
}

impl NetworkView {
    pub fn show(&mut self, ui: &mut Ui, view: &View, config: &Config) -> Vec<Action> {
        let mut actions = Vec::new();
        theme::apply(ui.ctx(), &config.appearance);
        self.panel.graph_aggregate = config.graph_aggregate;
        egui::CentralPanel::default()
            .frame(theme::window_frame())
            .show(ui, |ui| {
                ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
                egui::ScrollArea::vertical()
                    .id_salt("network-view")
                    .auto_shrink(false)
                    .show(ui, |ui| {
                        self.report_row(ui, view, config);
                        if verdict(ui, view) {
                            actions.push(Action::SignIn);
                        }
                        connection_card(ui, view);
                        ui.add_space(8.0);
                        path_card(ui, view, config, false);
                        self.networks(ui, view);
                        self.latency(ui, view, config);
                        self.probes(ui, view, config);
                        if let Some(public) = view.public {
                            ui.add_space(8.0);
                            card(ui, Section::Network, |ui| {
                                if public_card(ui, public) {
                                    actions.push(Action::RefreshPublic);
                                }
                            });
                        }
                        for (trace, name) in config.traces() {
                            ui.add_space(8.0);
                            card(ui, Section::Latency, |ui| {
                                hop_table(ui, view.history, &trace, &name)
                            });
                        }
                    });
            });
        actions
    }

    /// The Links with results in the range, the followed one first, each with its own Verdict
    /// while it is measured. A pick shows that Link in Latency.
    fn networks(&mut self, ui: &mut Ui, view: &View) {
        let links = links_in_range(view, self.panel.range);
        if links.is_empty() {
            return;
        }
        let followed = view.history.followed().cloned();
        ui.add_space(8.0);
        card(ui, Section::Network, |ui| {
            card_header(
                ui,
                RichText::new("Networks")
                    .color(accent(Section::Network))
                    .strong(),
                None,
                false,
            );
            for id in links {
                let is_followed = Some(&id) == followed.as_ref();
                let (color, status) = if is_followed {
                    let (headline, severity) = network_headline(view);
                    (severity_color(severity), headline)
                } else {
                    (theme::text_weak(), "Measured before; not now".to_string())
                };
                let shown = match &self.panel.link {
                    Some(l) => *l == id,
                    None => is_followed && !self.panel.compare,
                };
                let r = ui
                    .horizontal(|ui| {
                        dot(ui, color, 4.0);
                        let name = RichText::new(link_alias(&id, view.links)).strong();
                        let clicked = ui.selectable_label(shown, name).clicked();
                        ui.label(RichText::new(status).small().color(color));
                        clicked
                    })
                    .inner;
                if r {
                    self.panel.link = (!is_followed).then_some(id);
                    self.panel.compare = false;
                }
            }
        });
    }

    fn latency(&mut self, ui: &mut Ui, view: &View, config: &Config) {
        ui.add_space(8.0);
        let several = links_in_range(view, self.panel.range).len() > 1;
        card_edged(ui, Section::Latency, verdict_edge(view), |ui| {
            ui.horizontal(|ui| {
                for r in Range::ALL {
                    ui.selectable_value(&mut self.panel.range, r, r.label());
                }
                if several {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .toggle_value(&mut self.panel.compare, "Compare networks")
                            .clicked()
                        {
                            self.panel.link = None;
                        }
                    });
                }
            });
            self.panel
                .latency_card(ui, view, config, true, &[Series::Latency, Series::Loss]);
        });
    }

    /// One card per scheduled network Probe on the followed Link, two to a row: its stats now
    /// and a sparkline over the range, or why it sent nothing.
    fn probes(&self, ui: &mut Ui, view: &View, config: &Config) {
        let probes = card_probes(config);
        for pair in probes.chunks(2) {
            ui.add_space(8.0);
            ui.columns(2, |cols| {
                for (col, p) in cols.iter_mut().zip(pair) {
                    self.probe_card(col, view, config, p);
                }
            });
        }
    }

    fn probe_card(&self, ui: &mut Ui, view: &View, config: &Config, p: &Probe) {
        let followed = view.history.followed().cloned();
        let color = theme::probe(p, config.line_slot(p));
        let st = view.history.now_on(followed.as_ref(), p, view.now);
        let denied = view.history.denied_on(followed.as_ref(), p, view.now);
        card(ui, Section::Latency, |ui| {
            ui.horizontal(|ui| {
                dot(ui, color, 4.0);
                ui.label(RichText::new(config.probe_name(p)).strong());
            });
            // Two Probes can share a name, as Cloudflare over ICMP and HTTPS do; the URL tells them apart.
            ui.label(RichText::new(p.named()).small().color(theme::text_weak()));
            ui.label(RichText::new(probe_line(st.as_ref(), denied)).small());
            if denied {
                ui.label(
                    RichText::new("Not sent: the OS refused it, as a VPN does to other adapters.")
                        .small()
                        .color(theme::text_weak()),
                );
                return;
            }
            let points = self
                .panel
                .points(view, &[Key::Probe(followed.clone(), p.clone())]);
            let top = data_top(std::iter::once(points.as_slice()), None) * 1.1;
            let (rect, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), 28.0), egui::Sense::hover());
            spark(ui, rect, &points, top, self.panel.window(view), color);
        });
    }

    /// Copy report and Copy redacted report, which say Copied for two seconds.
    fn report_row(&mut self, ui: &mut Ui, view: &View, config: &Config) {
        let now = ui.input(|i| i.time);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Network")
                    .strong()
                    .size(theme::text_size(15.0)),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                for redact in [true, false] {
                    let label = match (self.copied, redact) {
                        (Some((at, r)), _) if r == redact && now - at < 2.0 => "Copied",
                        (_, true) => "Copy redacted report",
                        (_, false) => "Copy report",
                    };
                    if ui.button(label).clicked() {
                        ui.ctx().copy_text(report(view, config, redact));
                        self.copied = Some((now, redact));
                    }
                }
            });
        });
        if self.copied.is_some_and(|(at, _)| now - at < 2.0) {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(500));
        }
        ui.add_space(6.0);
    }
}

/// The network's Verdict: every Finding but Local Load's, naming the followed Link. True when
/// Sign in was clicked.
fn verdict(ui: &mut Ui, view: &View) -> bool {
    if view.diagnostics_off {
        ui.label(RichText::new("Diagnostics off").color(theme::text_weak()));
        return false;
    }
    let network: Vec<&Finding> = network_findings(view).collect();
    let (headline, severity) = network_headline(view);
    let color = severity_color(severity);
    banner_frame(color)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                dot(ui, color, 5.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(headline)
                            .size(theme::text_size(15.0))
                            .strong(),
                    )
                    .wrap(),
                );
            });
            for f in network.iter().skip(1) {
                ui.label(
                    RichText::new(format!("   {}", f.headline))
                        .small()
                        .color(severity_color(f.severity)),
                );
            }
            if let Some(l) = followed_link(view) {
                ui.label(RichText::new(&l.alias).small().color(theme::text_weak()));
            }
            sign_in(ui, view.findings)
        })
        .inner
}

fn network_findings<'a>(view: &View<'a>) -> impl Iterator<Item = &'a Finding> {
    view.findings
        .iter()
        .filter(|f| !matches!(f.domain, FaultDomain::LocalLoad | FaultDomain::Clear))
}

/// The worst network Finding's headline, else All clear.
fn network_headline(view: &View) -> (String, Severity) {
    network_findings(view)
        .next()
        .map_or(("All clear".into(), Severity::Ok), |f| {
            (f.headline.clone(), f.severity)
        })
}

/// Every Link with a Probe result in the range, the followed one first.
fn links_in_range(view: &View, range: Range) -> Vec<LinkId> {
    let followed = view.history.followed();
    let mut links: Vec<LinkId> = view
        .history
        .probe_keys(range.history(), view.now)
        .into_iter()
        .filter_map(|(l, _)| l)
        .chain(followed.cloned())
        .collect();
    links.sort_by_key(|l| (Some(l) != followed, l.clone()));
    links.dedup();
    links
}

/// The Probes that get a card: every scheduled network Probe but the Hop Traces and the Public
/// Address, which have their own sections.
fn card_probes(config: &Config) -> Vec<Probe> {
    config
        .scheduled()
        .into_iter()
        .map(|s| s.probe)
        .filter(|p| !p.is_local() && !matches!(p.scheme, Scheme::Trace { .. } | Scheme::Public))
        .collect()
}

fn probe_line(st: Option<&model::ProbeStat>, denied: bool) -> String {
    if denied {
        return "not sent".into();
    }
    let Some(st) = st else {
        return "—".into();
    };
    let rtt = st
        .rtt_ms
        .map(|r| model::rtt_text(r as f64))
        .unwrap_or("—".into());
    let jitter = st
        .jitter_ms
        .map(|j| format!("  ±{j:.0}"))
        .unwrap_or_default();
    format!("{rtt}  {:.0}% loss{jitter}", st.loss * 100.0)
}

/// The plain-text report (spec `rules/network-view.md`, Report). Redacted, a public IPv4
/// address keeps three octets and an IPv6 one two groups, and hop names are dropped; Targets
/// and private addresses identify nobody, so they stay.
pub fn report(view: &View, config: &Config, redact: bool) -> String {
    let spec = SPEC.split('"').nth(3).unwrap_or("?");
    let targets: Vec<IpAddr> = config
        .scheduled()
        .into_iter()
        .filter_map(|s| match s.probe.target {
            Target::Addr(a) => Some(a),
            _ => None,
        })
        .collect();
    let addr = |a: IpAddr| -> String {
        if redact && !targets.contains(&a) && !is_private(a) {
            mask(a)
        } else {
            a.to_string()
        }
    };
    let mut out = vec![format!(
        "blinkengraphs {} · spec {spec} · Windows",
        model::VERSION
    )];
    if redact {
        out.push("redacted: public addresses masked, hop names hidden".into());
    }
    out.push(String::new());
    out.push("Verdict".into());
    if view.diagnostics_off {
        out.push("  Diagnostics off".into());
    } else {
        let mut any = false;
        for f in network_findings(view) {
            out.push(format!("  {:?}: {}", f.severity, f.headline));
            any = true;
        }
        if !any {
            out.push("  All clear".into());
        }
    }
    out.push(String::new());
    out.push("Connection".into());
    if let Some(l) = followed_link(view) {
        out.push(format!("  Link: {}", l.alias));
        for a in [l.source_v4.map(IpAddr::V4), l.source_v6.map(IpAddr::V6)]
            .into_iter()
            .flatten()
        {
            out.push(format!("  Local: {}", addr(a)));
        }
    }
    if let Some(public) = view.public {
        for (v6, r) in [false, true].into_iter().zip(public) {
            if let Some(a) = public_address(r) {
                out.push(format!(
                    "  Public IPv{}: {}",
                    if v6 { 6 } else { 4 },
                    addr(a)
                ));
            }
        }
    }
    out.push(String::new());
    out.push("Probes".into());
    let followed = view.history.followed().cloned();
    for p in card_probes(config) {
        let st = view.history.now_on(followed.as_ref(), &p, view.now);
        let denied = view.history.denied_on(followed.as_ref(), &p, view.now);
        let url = match p.target {
            Target::Addr(a) => p.to_string().replace(&a.to_string(), &addr(a)),
            _ => p.to_string(),
        };
        out.push(format!("  {url}: {}", probe_line(st.as_ref(), denied)));
    }
    for (trace, name) in config.traces() {
        out.push(String::new());
        out.push(format!("Hop trace · {name}"));
        for h in view.history.hops(&trace) {
            let host = match h.addr {
                None => "???".to_string(),
                Some(a) if redact => addr(a),
                Some(a) => host(Some(a)),
            };
            let ms = |v: Option<f32>| v.map_or("—".into(), |v| format!("{v:.0}"));
            out.push(format!(
                "  {:>2}  {host}  {:.0}%  last {}  avg {}  best {}  worst {}",
                h.ttl,
                h.loss * 100.0,
                ms(h.last_ms),
                ms(h.avg_ms),
                ms(h.best_ms),
                ms(h.worst_ms)
            ));
        }
    }
    out.join("\n") + "\n"
}

fn is_private(a: IpAddr) -> bool {
    match a {
        // 100.64.0.0/10 is carrier-grade NAT space: shared by an ISP's customers, not anyone's.
        IpAddr::V4(v) => {
            v.is_private()
                || v.is_loopback()
                || v.is_link_local()
                || (v.octets()[0] == 100 && v.octets()[1] & 0xc0 == 64)
        }
        IpAddr::V6(v) => v.is_loopback() || v.is_unique_local() || v.is_unicast_link_local(),
    }
}

/// Keeps what an ISP is allocated: an IPv4 /24, an IPv6 /32.
fn mask(a: IpAddr) -> String {
    match a {
        IpAddr::V4(v) => {
            let o = v.octets();
            format!("{}.{}.{}.x", o[0], o[1], o[2])
        }
        IpAddr::V6(v) => {
            let s = v.segments();
            format!("{:x}:{:x}::x", s[0], s[1])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redaction_keeps_an_isp_s_allocation_and_private_space() {
        assert_eq!(mask("203.0.113.7".parse().unwrap()), "203.0.113.x");
        assert_eq!(mask("2001:db8:1234::1".parse().unwrap()), "2001:db8::x");
        assert!(is_private("192.168.1.1".parse().unwrap()));
        assert!(is_private("fd00::1".parse().unwrap()));
        assert!(!is_private("1.1.1.1".parse().unwrap()));
    }

    #[test]
    fn the_report_names_the_spec_release() {
        assert!(SPEC.split('"').nth(3).is_some_and(|v| v.contains('.')));
    }
}
