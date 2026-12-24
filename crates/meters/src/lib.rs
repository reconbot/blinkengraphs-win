use config::{Config, MenuIcon};
use history::{History, Key};
use model::{Metric, Probe, Role, Section, Series, Unit};
use render::{Cell, FontRef, Image, Meter, Status, Taskbar, cube_root, meter};

/// What a Section's Meter draws: its Probes' `meter` series (spec `rules/probe.md`, Options).
pub type Shown = [(Probe, Series)];

/// A Section's Meter series, or where none are set, what a Meter not on the Strip still
/// shows: the Section's first Metric, or the `icmp-ip4` member's latency and loss.
pub fn shown_or_default(config: &Config, section: Section) -> Vec<(Probe, Series)> {
    let shown = config.meter(section);
    if !shown.is_empty() {
        return shown;
    }
    let d = &config.diagnostics;
    if section == Section::Latency {
        let p = d.member(Role::IcmpIp4).row.url.clone().with_via(d.via());
        return vec![(p.clone(), Series::Latency), (p, Series::Loss)];
    }
    Metric::ALL
        .into_iter()
        .find(|m| m.section() == section)
        .map(|m| vec![(m.url().parse().expect("a local URL"), Series::Metric(m))])
        .unwrap_or_default()
}

/// The Probe the Latency Meter follows: the first with latency or loss on it.
fn latency_probe(shown: &Shown) -> Option<&Probe> {
    shown
        .iter()
        .find(|(_, s)| matches!(s, Series::Latency | Series::Loss))
        .map(|(p, _)| p)
}

fn has(shown: &Shown, s: Series) -> bool {
    shown.iter().any(|(_, x)| *x == s)
}

fn metrics(shown: &Shown) -> Vec<Metric> {
    shown.iter().filter_map(|(_, s)| s.metric()).collect()
}

/// Meter data a Section draws from, owned so a Strip can borrow many at once.
enum Data {
    Level(Vec<f32>),
    Duplex(Vec<f32>, Vec<f32>),
    Latency(Vec<Option<f32>>),
    Loss(Vec<bool>),
    Cores(Vec<f32>),
}

impl Data {
    fn meter(&self) -> Meter<'_> {
        match self {
            Data::Level(v) => Meter::Level(v),
            Data::Duplex(down, up) => Meter::Duplex { down, up },
            Data::Latency(v) => Meter::Latency(v),
            Data::Loss(v) => Meter::Loss(v),
            Data::Cores(v) => Meter::Cores(v),
        }
    }
}

fn series(section: Section, h: &History, shown: &Shown, n: usize, now: u64) -> Data {
    if section == Section::Latency {
        let Some(probe) = latency_probe(shown) else {
            return Data::Level(vec![]);
        };
        // One column a second, so a Pause shows as empty columns rather than old and new results
        // side by side. The newest seconds' Rounds may still be waiting for replies, so the
        // Meter ends where every Round has reported: a timeout plus a second.
        let end = now.saturating_sub(h.grace_s());
        let raw = h.by_second(
            &Key::Probe(h.link_of(probe).cloned(), probe.clone()),
            end,
            n,
        );
        let latency = has(shown, Series::Latency);
        let loss = has(shown, Series::Loss);
        if !latency {
            return Data::Loss(raw.iter().map(|r| loss && *r == Some(None)).collect());
        }
        let scale = latency_scale(h.now(probe, now).and_then(|s| s.baseline_ms));
        return Data::Latency(
            raw.into_iter()
                .map(|r| match r {
                    Some(Some(ms)) => Some((ms / scale).min(1.0)),
                    Some(None) if loss => None,
                    _ => Some(0.0),
                })
                .collect(),
        );
    }
    // Always on: `meter` can't take `cores` off the CPU Meter (spec `rules/probe.md`).
    if section == Section::Cpu {
        // The newest Sample only; a Pause or a stale Sample draws empty, as the graph would.
        let fresh = h.last_sample().filter(|s| s.at + 2 >= now);
        return Data::Cores(
            fresh
                .map(|s| s.per_core.iter().map(|v| v / 100.0).collect())
                .unwrap_or_default(),
        );
    }
    let seconds = |m: Metric| -> Vec<Option<f32>> {
        h.by_second(&Key::Metric(m), now, n)
            .into_iter()
            .map(Option::flatten)
            .collect()
    };
    let metrics = metrics(shown);
    if metrics.contains(&Metric::NetDown) && metrics.contains(&Metric::NetUp) {
        let down = seconds(Metric::NetDown);
        let up = seconds(Metric::NetUp);
        let max = down
            .iter()
            .chain(&up)
            .flatten()
            .fold(1e6f32, |a, b| a.max(*b)) as f64;
        let norm = |v: Vec<Option<f32>>| {
            v.into_iter()
                .map(|x| cube_root(x.unwrap_or(0.0) as f64, max))
                .collect::<Vec<_>>()
        };
        return Data::Duplex(norm(down), norm(up));
    }
    match metrics.first() {
        Some(&m) => Data::Level(normalize(m, &seconds(m))),
        None => Data::Level(vec![]),
    }
}

pub fn latency_scale(baseline_ms: Option<f32>) -> f32 {
    (baseline_ms.unwrap_or(20.0) * 4.0).max(100.0)
}

/// Draws one Section's Meter at `px` from the last `px` samples, showing `shown`.
pub fn draw(
    section: Section,
    h: &History,
    config: &Config,
    shown: &Shown,
    px: u32,
    taskbar: Taskbar,
    now: u64,
) -> Image {
    let pal = config.appearance.taskbar_palette(taskbar);
    let img = meter(
        section,
        &series(section, h, shown, px as usize, now).meter(),
        px,
        &pal,
    );
    if pal.shade == taskbar {
        img
    } else {
        render::backed(img, &pal)
    }
}

fn normalize(m: Metric, raw: &[Option<f32>]) -> Vec<f32> {
    let vals = raw.iter().map(|v| v.unwrap_or(0.0));
    match m.unit() {
        Unit::Percent => vals.map(|v| (v / 100.0).clamp(0.0, 1.0)).collect(),
        Unit::BytesPerSec | Unit::PerSec => {
            let max = raw.iter().flatten().fold(1.0f32, |a, b| a.max(*b)) as f64;
            vals.map(|v| cube_root(v as f64, max)).collect()
        }
        Unit::Millis => vals.map(|v| (v / 100.0).clamp(0.0, 1.0)).collect(),
        Unit::Count => vals.map(|v| (v / 8.0).clamp(0.0, 1.0)).collect(),
    }
}

/// The Latency Meter's Probe summarized as the user chose (default: median over 30 s).
fn summary(h: &History, config: &Config, probe: &Probe, now: u64) -> history::Summary {
    let v = config.probe_view(probe);
    h.aggregate(probe, now, v.window_secs, v.aggregate)
}

fn value_text(section: Section, h: &History, config: &Config, shown: &Shown, now: u64) -> String {
    let s = h.last_sample();
    let get = |m| s.map(|s| s.get(m)).unwrap_or(0.0);
    if section == Section::Latency {
        let Some(probe) = latency_probe(shown) else {
            return String::new();
        };
        let st = summary(h, config, probe, now);
        let loss = format!("{:.0}%", st.loss * 100.0);
        return match (has(shown, Series::Latency), st.value) {
            (false, _) => format!("{loss} loss"),
            (true, None) => "no reply".into(),
            (true, Some(r)) if st.loss > 0.0 && has(shown, Series::Loss) => {
                format!("{r:.0}ms {loss}")
            }
            (true, Some(r)) => model::rtt_text(r as f64),
        };
    }
    let mut metrics = metrics(shown);
    if section == Section::Cpu && metrics.is_empty() {
        metrics.push(Metric::CpuBusy);
    }
    if metrics.contains(&Metric::NetDown) && metrics.contains(&Metric::NetUp) {
        return format!(
            "{}/s",
            verdict::bytes(get(Metric::NetDown) + get(Metric::NetUp))
        );
    }
    let Some(&m) = metrics.first() else {
        return String::new();
    };
    match m.unit() {
        Unit::Percent => format!("{:.0}%", get(m)),
        Unit::BytesPerSec => format!("{}/s", verdict::bytes(get(m))),
        Unit::Millis => format!("{:.0} ms", get(m)),
        _ => format!("{:.0}", get(m)),
    }
}

/// One Strip cell per Section whose Probes put series on its Meter.
pub fn strip(
    h: &History,
    config: &Config,
    height: u32,
    scale: f32,
    font: Option<&FontRef>,
    taskbar: Taskbar,
    now: u64,
) -> Image {
    let owned: Vec<(Section, String, Data)> = Section::ALL
        .into_iter()
        .filter_map(|section| {
            let shown = config.meter(section);
            (!shown.is_empty()).then(|| {
                (
                    section,
                    value_text(section, h, config, &shown, now),
                    series(section, h, &shown, 60, now),
                )
            })
        })
        .collect();
    let cells: Vec<Cell> = owned
        .iter()
        .map(|(section, value, series)| Cell {
            section: *section,
            value: value.clone(),
            meter: series.meter(),
        })
        .collect();
    let pal = config.appearance.taskbar_palette(taskbar);
    let backed = pal.shade != taskbar;
    render::strip(&cells, height, scale, font, &pal, backed)
}

/// The Menu Icon drawn while the Strip is attached.
pub fn menu_icon(
    h: &History,
    config: &Config,
    findings: &[verdict::Finding],
    px: u32,
    taskbar: Taskbar,
    now: u64,
) -> Image {
    match config.menu_icon {
        MenuIcon::App => render::app_icon(px, &config.appearance.taskbar_palette(taskbar), None),
        MenuIcon::Verdict => {
            // Uncolored with Diagnostics off, and where the Verdict judges nothing yet.
            let status = findings.first().and_then(|f| f.judged()).map(|s| match s {
                verdict::Severity::Crit => Status::Crit,
                verdict::Severity::Warn => Status::Warn,
                _ => Status::Ok,
            });
            render::app_icon(px, &config.appearance.taskbar_palette(taskbar), status)
        }
        MenuIcon::Meter(section) => {
            let shown = shown_or_default(config, section);
            draw(section, h, config, &shown, px, taskbar, now)
        }
    }
}

/// Windows truncates notification-area tooltips to 128 characters.
pub fn tooltip(
    section: Section,
    h: &History,
    config: &Config,
    findings: &[verdict::Finding],
    now: u64,
) -> String {
    let body = detail(section, h, config, now);
    let headline = findings.first().map(|f| f.headline.as_str()).unwrap_or("");
    let mut t = format!("{body}\n{headline}");
    if t.len() > 127 {
        let mut cut = 124;
        while !t.is_char_boundary(cut) {
            cut -= 1;
        }
        t.truncate(cut);
        t.push_str("...");
    }
    t
}

/// A Section's one-line summary: the tooltip without the Verdict.
pub fn detail(section: Section, h: &History, config: &Config, now: u64) -> String {
    let s = h.last_sample();
    let get = |m| s.map(|s| s.get(m)).unwrap_or(0.0);
    match section {
        Section::Cpu => format!("CPU {:.0}%", get(Metric::CpuBusy)),
        Section::Memory => format!(
            "{} {:.0}%  RAM {:.0}%  paging in {}/s",
            // What `MemCommit` holds there (ADR 0053).
            if cfg!(target_os = "linux") {
                "RAM+swap"
            } else {
                "Commit"
            },
            get(Metric::MemCommit),
            get(Metric::MemPhysical),
            verdict::bytes(get(Metric::MemPageIns))
        ),
        Section::Network => format!(
            "Down {}/s  Up {}/s",
            verdict::bytes(get(Metric::NetDown)),
            verdict::bytes(get(Metric::NetUp))
        ),
        Section::Disk => format!(
            "Disk {:.0}% busy  {:.0} ms",
            get(Metric::DiskBusy),
            get(Metric::DiskResponse)
        ),
        Section::Latency => {
            let shown = shown_or_default(config, section);
            let Some(probe) = latency_probe(&shown) else {
                return "No Probe on the Latency Meter".into();
            };
            let st = summary(h, config, probe, now);
            let v = config.probe_view(probe);
            let rtt = st
                .value
                .map(|r| format!("{} {}", v.aggregate.label(), model::rtt_text(r as f64)))
                .unwrap_or("no reply".into());
            format!(
                "{} {rtt}  {:.0}% loss over {}",
                config.probe_name(probe),
                st.loss * 100.0,
                config::ProbeView::window_label(v.window_secs)
            )
        }
    }
}

/// What the command line's `status` prints (ADR 0024): the Verdict, each Section's readout,
/// and each Link's Probe stats over the recent window.
pub fn status(
    h: &History,
    config: &Config,
    findings: &[verdict::Finding],
    links: &[model::Link],
    public: Vec<String>,
    paused: bool,
    now: u64,
) -> ipc::Status {
    // As serde writes it, which is how the spec's vectors spell it.
    fn spelled<T: serde::Serialize>(v: &T) -> String {
        serde_json::to_value(v)
            .ok()
            .and_then(|v| v.as_str().map(String::from))
            .unwrap_or_default()
    }
    let probes_on = |id: Option<&model::LinkId>| -> Vec<ipc::ProbeStatus> {
        let mut probes: Vec<model::Probe> = h
            .series_keys()
            .into_iter()
            .filter(|(l, _)| l.as_ref() == id)
            .map(|(_, p)| p)
            .collect();
        // History holds them in no order; a reader wants the same one every time.
        probes.sort_by_key(ToString::to_string);
        probes.dedup();
        probes
            .into_iter()
            .filter_map(|p| {
                if h.denied_on(id, &p, now) {
                    return Some(ipc::ProbeStatus {
                        probe: p.to_string(),
                        denied: true,
                        ..Default::default()
                    });
                }
                let st = h.now_on(id, &p, now)?;
                Some(ipc::ProbeStatus {
                    probe: p.to_string(),
                    loss: st.loss,
                    rtt_ms: st.rtt_ms,
                    baseline_ms: st.baseline_ms,
                    jitter_ms: st.jitter_ms,
                    denied: false,
                })
            })
            .collect()
    };
    let links = if links.is_empty() {
        vec![ipc::LinkStatus {
            followed: true,
            probes: probes_on(None),
            ..Default::default()
        }]
    } else {
        links
            .iter()
            .map(|l| ipc::LinkStatus {
                alias: l.alias.clone(),
                kind: match l.kind {
                    model::LinkKind::Ethernet => "ethernet",
                    model::LinkKind::WiFi => "wifi",
                    model::LinkKind::Vpn => "vpn",
                    model::LinkKind::Cellular => "cellular",
                    model::LinkKind::Other => "other",
                }
                .into(),
                followed: h.followed() == Some(&l.id),
                probes: probes_on(Some(&l.id)),
            })
            .collect()
    };
    ipc::Status {
        at: now,
        paused,
        findings: findings
            .iter()
            .map(|f| ipc::Finding {
                rule: f.rule.map(|r| spelled(&r)),
                severity: spelled(&f.severity),
                domain: spelled(&f.domain),
                headline: f.headline.clone(),
            })
            .collect(),
        sections: Section::ALL
            .into_iter()
            .map(|s| {
                let shown = shown_or_default(config, s);
                ipc::SectionStatus {
                    section: s.label().into(),
                    value: value_text(s, h, config, &shown, now),
                    detail: detail(s, h, config, now),
                }
            })
            .collect(),
        links,
        public,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meters_render_every_section_from_fixture_history() {
        let mut h = History::open(None, Config::default().history_limits());
        let s = fixtures::all().remove(2);
        fixtures::populate(&mut h, &s, 1_800_000_000);
        let c = Config::default();
        for section in Section::ALL {
            let img = draw(
                section,
                &h,
                &c,
                &shown_or_default(&c, section),
                24,
                Taskbar::Dark,
                1_800_000_000,
            );
            assert_eq!(img.width(), 24);
            assert!(
                img.pixels().iter().any(|p| p.alpha() == 255),
                "{section:?} drew nothing"
            );
        }
    }

    #[test]
    fn the_strip_draws_for_the_taskbar_not_the_panel_theme() {
        let mut h = History::open(None, Config::default().history_limits());
        fixtures::populate(&mut h, &fixtures::all().remove(2), 1_800_000_000);
        let at = 1_800_000_000;
        let draw = |c: &Config| strip(&h, c, 40, 1.0, None, Taskbar::Light, at);
        let dark_panel = Config::default();
        let mut light = Config::default();
        light.appearance.mode = config::Mode::Light;
        let mut forced = Config::default();
        forced.appearance.taskbar = config::Mode::Dark;
        assert_eq!(draw(&dark_panel).pixels(), draw(&light).pixels());
        assert_ne!(draw(&dark_panel).pixels(), draw(&forced).pixels());
    }

    #[test]
    fn status_carries_the_verdict_readouts_and_probes() {
        let mut h = History::open(None, Config::default().history_limits());
        let at = 1_800_000_000;
        fixtures::populate(&mut h, &fixtures::all().remove(2), at);
        let c = Config::default();
        let findings = vec![verdict::Finding {
            rule: Some(verdict::Rule::IspLoss),
            domain: verdict::FaultDomain::Isp,
            severity: verdict::Severity::Crit,
            headline: "ISP dropping packets".into(),
        }];
        let s = status(&h, &c, &findings, &[], vec![], false, at);
        assert_eq!(s.at, at);
        // The spec's spellings, as the Verdict record writes them.
        assert_eq!(s.findings[0].rule.as_deref(), Some("isp-loss"));
        assert_eq!(s.findings[0].severity, "Crit");
        assert_eq!(s.findings[0].domain, "Isp");
        let labels: Vec<&str> = s.sections.iter().map(|x| x.section.as_str()).collect();
        assert_eq!(labels, ["CPU", "MEM", "NET", "HD", "PING"]);
        assert!(s.sections.iter().all(|x| !x.detail.is_empty()));
        assert!(
            s.sections.iter().all(|x| !x.value.is_empty()),
            "a Section off the Strip still has a readout: {:?}",
            s.sections
        );
        let mem = &s.sections[1].detail;
        assert!(mem.contains("paging in") && mem.ends_with("/s"), "{mem}");
        assert_eq!(s.links.len(), 1);
        assert!(!s.links[0].probes.is_empty(), "fixture Probes have stats");
        // It survives the pipe.
        let json = serde_json::to_string(&s).unwrap();
        assert_eq!(serde_json::from_str::<ipc::Status>(&json).unwrap(), s);
    }

    #[test]
    fn a_dark_strip_on_a_light_taskbar_brings_its_own_background() {
        let mut h = History::open(None, Config::default().history_limits());
        let at = 1_800_000_000;
        fixtures::populate(&mut h, &fixtures::all().remove(2), at);
        let corner = |c: &Config| {
            let img = strip(&h, c, 40, 1.0, None, Taskbar::Light, at);
            // A cell's top-left pixel, inside the padding band, above any graph bar.
            img.pixel(0, 4).unwrap().alpha()
        };
        let mut forced = Config::default();
        forced.appearance.taskbar = config::Mode::Dark;
        assert_eq!(corner(&forced), 0xff, "opaque dark backing");
        assert!(
            corner(&Config::default()) < 0x20,
            "a matching taskbar keeps its tint"
        );
    }

    #[test]
    fn the_cpu_meter_draws_a_bar_per_core_by_default() {
        let mut h = History::open(None, Config::default().history_limits());
        let at = 1_800_000_000;
        fixtures::populate(&mut h, &fixtures::all().remove(2), at);
        let c = Config::default();
        let shown = shown_or_default(&c, Section::Cpu);
        let Data::Cores(cores) = series(Section::Cpu, &h, &shown, 60, at) else {
            panic!("not a Cores Meter");
        };
        assert_eq!(cores.len(), h.last_sample().unwrap().per_core.len());
        let busy = vec![("cpu://".parse().unwrap(), Series::Metric(Metric::CpuBusy))];
        assert!(
            matches!(series(Section::Cpu, &h, &busy, 60, at), Data::Cores(_)),
            "a config without cores still draws them"
        );
        let cores_only = vec![("cpu://".parse().unwrap(), Series::Cores)];
        assert!(value_text(Section::Cpu, &h, &c, &cores_only, at).ends_with('%'));
    }

    #[test]
    fn tooltip_fits_windows_limit() {
        let mut h = History::open(None, Config::default().history_limits());
        fixtures::populate(&mut h, &fixtures::all().remove(1), 1_800_000_000);
        let long = vec![verdict::Finding {
            rule: None,
            domain: verdict::FaultDomain::Isp,
            severity: verdict::Severity::Crit,
            headline: "x".repeat(300),
        }];
        for section in Section::ALL {
            assert!(tooltip(section, &h, &Config::default(), &long, 1_800_000_000).len() < 128);
        }
    }
}
