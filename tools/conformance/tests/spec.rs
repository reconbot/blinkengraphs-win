use history::Row;
use history::archive::Archive;
use history::pause::{Pause, Resume};
use history::range::{GraphPoint, Range, Source, Sources, State};
use model::{Probe, ProbeStat};
use serde_json::{Value, json};
use std::{fs, path::PathBuf};

const NOW: u64 = 1_800_000_000;

fn spec(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../spec")
        .join(rel)
}

fn load(rel: &str) -> Value {
    serde_json::from_str(&fs::read_to_string(spec(rel)).unwrap()).unwrap()
}

/// Every vector in a folder, by file name.
fn vectors(dir: &str) -> Vec<(String, Value)> {
    let mut out: Vec<_> = fs::read_dir(spec(&format!("vectors/{dir}")))
        .expect("spec/ missing: run git submodule update --init")
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .map(|p| {
            let v = serde_json::from_str(&fs::read_to_string(&p).unwrap()).unwrap();
            (p.file_name().unwrap().to_string_lossy().into_owned(), v)
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    assert!(!out.is_empty(), "no vectors in spec/vectors/{dir}");
    out
}

/// Two decimals, as the vectors carry them.
fn r2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn opt(v: &Value) -> Option<f32> {
    v.as_f64().map(|x| x as f32)
}

/// History as the app opens it, from the merged defaults.
fn limits() -> history::Limits {
    config::Config::default().history_limits()
}

fn icmp_1111() -> Probe {
    "icmp://1.1.1.1".parse().unwrap()
}

fn stat(v: &Value) -> ProbeStat {
    ProbeStat {
        loss: v["loss"].as_f64().unwrap() as f32,
        rtt_ms: opt(&v["rtt_ms"]),
        baseline_ms: opt(&v["baseline_ms"]),
        jitter_ms: opt(&v["jitter_ms"]),
    }
}

fn r2o(v: Option<f32>) -> Option<f64> {
    v.map(|x| r2(x as f64))
}

fn stat_json(st: &ProbeStat) -> Value {
    json!({
        "loss": r2(st.loss as f64),
        "rtt_ms": r2o(st.rtt_ms),
        "baseline_ms": r2o(st.baseline_ms),
        "jitter_ms": r2o(st.jitter_ms),
    })
}

#[test]
fn verdict() {
    for (name, v) in vectors("verdict") {
        let i = &v["input"];
        let mut members = Vec::new();
        let mut local = verdict::Local::default();
        let mut captive = None;
        for m in i["diagnostics"].as_array().unwrap() {
            let role: model::Role = serde_json::from_value(m["role"].clone()).unwrap();
            let probe: Probe = m["url"].as_str().unwrap().parse().unwrap();
            let last = &m["last"];
            match role {
                model::Role::Cpu => local.cpu_busy = last["busy"].as_f64(),
                model::Role::Memory => {
                    local.memory = Some((
                        serde_json::from_value(last["pressure"].clone()).unwrap(),
                        last["page_ins"].as_f64().unwrap(),
                    ))
                }
                model::Role::Disk => {
                    local.disks = Some(
                        last["disks"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|d| model::Disk {
                                busy: d["busy"].as_f64().unwrap(),
                                response_ms: d["response_ms"].as_f64().unwrap(),
                            })
                            .collect(),
                    )
                }
                model::Role::Net => local.net_up = last["up"].as_f64(),
                model::Role::CaptivePortal => {
                    captive = Some(verdict::Captive {
                        http_status: last["http_status"].as_u64().unwrap() as u16,
                        body_bytes: last["body_bytes"].as_u64().unwrap(),
                    })
                }
                _ => members.push(verdict::Member {
                    role,
                    probe,
                    stat: stat(&m["stat"]),
                }),
            }
        }
        let got = verdict::diagnose(&verdict::Input {
            members: &members,
            local,
            captive,
            upload_peak_bps: i["upload_peak_bps"].as_f64().unwrap_or(0.0),
            via_vpn: i["via_vpn"].as_bool().unwrap_or(false),
            captive_portal: i["captive_portal"].as_bool().unwrap_or(false),
        });
        assert_eq!(json!(got), v["expected"], "verdict/{name}");
        // Settling tracks Findings by rule; only All clear has none.
        for f in &got {
            assert_eq!(
                f.rule.is_none(),
                f.domain == verdict::FaultDomain::Clear,
                "verdict/{name}: {}",
                f.headline
            );
        }
    }
}

#[test]
fn episodes() {
    for (name, v) in vectors("episodes") {
        let mut episodes = verdict::Episodes::default();
        for step in v["steps"].as_array().unwrap() {
            if step["after_pause"].as_bool() == Some(true) {
                episodes.pause();
            }
            let shown: Vec<verdict::Finding> = step["verdict"]
                .as_array()
                .unwrap()
                .iter()
                .map(|f| verdict::Finding {
                    rule: f
                        .get("rule")
                        .map(|r| serde_json::from_value(r.clone()).unwrap()),
                    domain: serde_json::from_value(f["domain"].clone()).unwrap(),
                    severity: serde_json::from_value(f["severity"].clone()).unwrap(),
                    headline: f["headline"].as_str().unwrap().into(),
                })
                .collect();
            episodes.observe(step["at"].as_u64().unwrap(), &shown, None);
        }
        assert_eq!(json!(episodes.list), v["expected"], "episodes/{name}");
    }
}

/// A step's `firing`: the rules' Findings, each with its `rule` id; none when left out.
fn firing(step: &Value) -> Vec<verdict::Finding> {
    step["firing"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|f| verdict::Finding {
            rule: Some(serde_json::from_value(f["rule"].clone()).unwrap()),
            domain: serde_json::from_value(f["domain"].clone()).unwrap(),
            severity: serde_json::from_value(f["severity"].clone()).unwrap(),
            headline: f["headline"].as_str().unwrap().into(),
        })
        .collect()
}

#[test]
fn verdict_state() {
    for (name, v) in vectors("verdict-state") {
        let t = verdict::Timing {
            sustain_s: v["sustain_s"].as_f64().unwrap(),
            hold_s: v["hold_s"].as_f64().unwrap(),
        };
        let mut machine = verdict::Machine::default();
        let mut link = "";
        for step in v["steps"].as_array().unwrap() {
            link = step["link"].as_str().unwrap_or(link);
            let at = step["at"].as_f64().unwrap();
            let firing = firing(step);
            let run = verdict::Run {
                diagnostics_on: step["diagnostics_on"].as_bool().unwrap_or(true),
                paused: step["paused"].as_bool().unwrap_or(false),
                offline: step["offline"].as_str().map(str::to_string),
                link,
                evidence: step["evidence"].as_bool().unwrap_or(false),
                firing: &firing,
            };
            let got = machine.run(at, run, t);
            let state = match machine.state() {
                verdict::State::Off => "Off",
                verdict::State::Paused => "Paused",
                verdict::State::Offline(_) => "Offline",
                verdict::State::Checking => "Checking",
                verdict::State::Judged => "Judged",
            };
            let expected = &step["expected"];
            assert_eq!(state, expected["state"], "verdict-state/{name} at {at}");
            assert_eq!(
                json!(got),
                expected["verdict"],
                "verdict-state/{name} at {at}"
            );
        }
    }
}

#[test]
fn verdict_settling() {
    for (name, v) in vectors("verdict-settling") {
        let t = verdict::Timing {
            sustain_s: v["sustain_s"].as_f64().unwrap(),
            hold_s: v["hold_s"].as_f64().unwrap(),
        };
        let mut settler = verdict::Settler::default();
        for step in v["steps"].as_array().unwrap() {
            if step["after_pause"].as_bool() == Some(true) {
                settler.reset();
            }
            let firing = firing(step);
            let at = step["at"].as_f64().unwrap();
            let got = settler.settle(at, &firing, t);
            assert_eq!(
                json!(got),
                step["expected"],
                "verdict-settling/{name} at {at}"
            );
        }
    }
}

#[test]
fn probe_stats() {
    for (name, v) in vectors("probe-stats") {
        let results: Vec<(u64, Option<f32>)> = v["results"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                let ok = r["status"] == "success";
                (r["at"].as_u64().unwrap(), opt(&r["rtt_ms"]).filter(|_| ok))
            })
            .collect();
        assert_eq!(
            v["recent_window_s"].as_u64().unwrap(),
            limits().recent_window_s,
            "probe-stats/{name} window"
        );
        let window_s =
            history::window_s(limits().recent_window_s, v["interval_s"].as_f64().unwrap());
        let got = history::probe_stats(
            &results,
            v["now"].as_u64().unwrap(),
            window_s,
            v["raw_s"].as_u64().unwrap(),
        );
        let want = &v["expected"];
        match got {
            None => assert!(want.is_null(), "probe-stats/{name}: no stats, want {want}"),
            Some(st) => {
                let got = stat_json(&st);
                for k in ["loss", "rtt_ms", "baseline_ms", "jitter_ms"] {
                    let close = match (got[k].as_f64(), want[k].as_f64()) {
                        (Some(a), Some(b)) => (a - b).abs() <= 0.01,
                        (a, b) => a.is_none() && b.is_none(),
                    };
                    assert!(close, "probe-stats/{name} {k}: got {got}, want {want}");
                }
            }
        }
    }
}

#[test]
fn hop_trace() {
    let trace = icmp_1111();
    for (name, v) in vectors("hop-trace") {
        assert_eq!(
            v["hop_window"].as_u64().unwrap() as usize,
            limits().hop_window,
            "hop-trace/{name}"
        );
        let mut h = history::History::open(None, limits());
        for (i, tick) in v["ticks"].as_array().unwrap().iter().enumerate() {
            for hop in tick.as_array().unwrap() {
                h.record_hop(&model::HopResult {
                    trace: trace.clone(),
                    at: NOW + i as u64,
                    ttl: hop["ttl"].as_u64().unwrap() as u8,
                    addr: hop["addr"].as_str().map(|a| a.parse().unwrap()),
                    rtt_ms: opt(&hop["rtt_ms"]),
                    reached: hop["reached"].as_bool().unwrap(),
                });
            }
        }
        let got: Vec<Value> = h
            .hops(&trace)
            .iter()
            .map(|x| {
                json!({
                    "ttl": x.ttl, "addr": x.addr, "sent": x.sent, "loss": r2(x.loss as f64),
                    "last_ms": r2o(x.last_ms), "best_ms": r2o(x.best_ms),
                    "avg_ms": r2o(x.avg_ms), "worst_ms": r2o(x.worst_ms),
                })
            })
            .collect();
        assert_eq!(json!(got), v["expected"], "hop-trace/{name}");
    }
}

#[test]
fn hop_latency() {
    let trace = icmp_1111();
    for (name, v) in vectors("hop-latency") {
        let mut limits = limits();
        limits.hop_window = v["hop_window"].as_u64().unwrap() as usize;
        let mut h = history::History::open(None, limits);
        for (i, tick) in v["ticks"].as_array().unwrap().iter().enumerate() {
            for hop in tick.as_array().unwrap() {
                h.record_hop(&model::HopResult {
                    trace: trace.clone(),
                    at: NOW + i as u64,
                    ttl: hop["ttl"].as_u64().unwrap() as u8,
                    addr: hop["addr"].as_str().map(|a| a.parse().unwrap()),
                    rtt_ms: opt(&hop["rtt_ms"]),
                    reached: hop["reached"].as_bool().unwrap(),
                });
            }
        }
        let got: Vec<Value> = h
            .hops(&trace)
            .iter()
            .map(|x| json!({"ttl": x.ttl, "rtts": x.rtts}))
            .collect();
        assert_eq!(json!(got), v["expected"], "hop-latency/{name}");
    }
}

#[test]
fn meters() {
    for p in load("vectors/meters/cube-root.json")["points"]
        .as_array()
        .unwrap()
    {
        let got = render::cube_root(p["value"].as_f64().unwrap(), p["max"].as_f64().unwrap());
        let want = p["normalized"].as_f64().unwrap();
        assert!((got as f64 - want).abs() < 1e-6, "cube-root {p}: got {got}");
    }
    for p in load("vectors/meters/latency-scale.json")["points"]
        .as_array()
        .unwrap()
    {
        let scale = meters::latency_scale(opt(&p["baseline_ms"]));
        assert_eq!(
            scale as f64,
            p["scale_ms"].as_f64().unwrap(),
            "latency-scale {p}"
        );
        for n in p["normalized"].as_array().unwrap() {
            let rtt = n["rtt_ms"].as_f64().unwrap() as f32;
            assert_eq!(
                r2((rtt / scale).min(1.0) as f64),
                n["value"].as_f64().unwrap(),
                "latency-scale {n}"
            );
        }
    }
}

fn bits(v: &Value) -> f64 {
    f64::from_bits(u64::from_str_radix(v["bits"].as_str().unwrap(), 16).unwrap())
}

/// The exact value is `bits`; `value` is a readable label that serde_json can parse an ULP off.
fn exact(mut v: Value) -> Value {
    match &mut v {
        Value::Object(o) if o.contains_key("bits") => {
            o.remove("value");
        }
        Value::Object(o) => o.values_mut().for_each(|x| *x = exact(x.take())),
        Value::Array(a) => a.iter_mut().for_each(|x| *x = exact(x.take())),
        _ => {}
    }
    v
}

fn bits_json(v: f64) -> Value {
    json!({"value": v, "bits": format!("{:016x}", v.to_bits())})
}

fn row_json(m: &history::Row) -> Value {
    json!({
        "n": m.n, "lost": m.lost,
        "sum": (m.n > 0).then(|| bits_json(m.sum)),
        "min": (m.n > 0).then(|| bits_json(m.min)),
        "max": (m.n > 0).then(|| bits_json(m.max)),
        "sk": m.sketch.encode().iter().map(|b| format!("{b:02x}")).collect::<String>(),
    })
}

#[test]
fn sketch() {
    for c in load("vectors/sketch/index.json")["cases"]
        .as_array()
        .unwrap()
    {
        let v = bits(&c["value"]);
        let i = history::sketch_index(v);
        assert_eq!(json!(i), c["index"], "sketch index of {v}");
        assert_eq!(
            exact(json!(i.map(|i| bits_json(history::sketch_rep(i))))),
            exact(c["rep"].clone()),
            "sketch rep of {v}"
        );
    }
    let minutes: Vec<history::Row> = load("vectors/sketch/minutes.json")["cases"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            let values: Vec<Option<f32>> =
                c["values"].as_array().unwrap().iter().map(opt).collect();
            let m = history::Row::of(&values);
            assert_eq!(
                exact(row_json(&m)),
                exact(c["minute"].clone()),
                "sketch minute of {values:?}"
            );
            m
        })
        .collect();
    let merge = load("vectors/sketch/merge.json");
    let mut acc = history::Row::default();
    for m in &minutes {
        acc.merge(m);
    }
    assert_eq!(
        exact(row_json(&acc)),
        exact(merge["merged"].clone()),
        "sketch merge"
    );
    assert_eq!(
        r2(acc.loss() as f64),
        merge["loss"].as_f64().unwrap(),
        "sketch merge loss"
    );
    for a in model::Aggregate::ALL {
        assert_eq!(
            exact(acc.value(a).map(bits_json).unwrap_or(Value::Null)),
            exact(merge["aggregates"][a.label()].clone()),
            "sketch aggregate {}",
            a.label()
        );
    }
}

#[test]
fn defaults_merge() {
    for c in load("vectors/defaults/merge.json")["cases"]
        .as_array()
        .unwrap()
    {
        let got = config::defaults::merge(c["base"].clone(), c["override"].clone());
        assert_eq!(got, c["expected"], "defaults merge: {}", c["name"]);
    }
}

#[test]
fn public_address() {
    use probe::public::{Reading, Source, read};
    for (name, v) in vectors("public-address") {
        let i = &v["input"];
        let txt: Option<Vec<String>> = i["dns_txt"]
            .as_array()
            .map(|a| a.iter().map(|s| s.as_str().unwrap().to_string()).collect());
        let with_asn = |asn: Option<String>, mut o: Value| {
            if let Some(a) = asn {
                o["asn"] = json!(a);
            }
            o
        };
        let got = match read(
            i["family"] == "ipv6",
            txt.as_deref(),
            i["https_body"].as_str(),
        ) {
            Reading::None => json!({"state": "none"}),
            Reading::Nat64(a) => json!({"state": "nat64", "address": a.to_string()}),
            Reading::Agree { address, asn } => with_asn(
                asn,
                json!({"state": "agree", "address": address.to_string()}),
            ),
            Reading::Differ { dns, https, asn } => with_asn(
                asn,
                json!({"state": "differ", "dns": dns.to_string(), "https": https.to_string()}),
            ),
            Reading::Single {
                address,
                source,
                asn,
            } => with_asn(
                asn,
                json!({"state": "single", "address": address.to_string(),
                       "source": if source == Source::Dns { "dns" } else { "https" }}),
            ),
        };
        assert_eq!(got, v["expected"], "public-address/{name}");
    }
}

/// The Default preset in each Appearance against the spec's tokens: the base file is dark;
/// light replaces each color its file has (spec `tokens/README.md`).
#[test]
fn palette_matches_the_tokens() {
    use model::Section;
    use palette::{Palette, Preset, Shade};
    let base = load("tokens/blinkengraphs.tokens.json");
    let light = load("tokens/blinkengraphs.light.tokens.json");
    for shade in [Shade::Dark, Shade::Light] {
        let p = Palette::new(Preset::Default, shade, &Default::default());
        let tok = |path: &str| {
            let find = |t: &Value| {
                path.split('.').fold(&t["color"], |v, k| &v[k])["$value"]
                    .as_str()
                    .map(str::to_string)
            };
            (shade == Shade::Light)
                .then(|| find(&light))
                .flatten()
                .or_else(|| find(&base))
                .unwrap()
        };
        let hex = |c: palette::Rgb| String::from(c);
        for (s, k) in [
            (Section::Cpu, "cpu"),
            (Section::Memory, "memory"),
            (Section::Network, "network"),
            (Section::Disk, "disk"),
            (Section::Latency, "latency"),
        ] {
            assert_eq!(
                hex(p.section(s)),
                tok(&format!("section.{k}")),
                "{shade:?} section.{k}"
            );
        }
        for (c, k) in [
            (p.upload, "section.upload"),
            (p.loss, "loss"),
            (p.ok, "severity.ok"),
            (p.warn, "severity.warn"),
            (p.crit, "severity.crit"),
            (p.bg, "surface.background"),
            (p.card, "surface.card"),
            (p.card_edge, "surface.card-edge"),
            (p.text, "surface.text"),
            (p.text_weak, "surface.text-weak"),
            (p.accent, "surface.accent"),
            (p.accent_text, "surface.accent-text"),
        ] {
            assert_eq!(hex(c), tok(k), "{shade:?} {k}");
        }
    }
    let th = |k: &str| base["threshold"][k]["$value"].as_f64().unwrap() as f32;
    assert_eq!(palette::METER_WARN, th("meter-warn"));
    assert_eq!(palette::METER_CRIT, th("meter-crit"));
}

/// Every Theme the spec ships is offered, and draws its file's colors and Style (spec
/// `tokens/README.md`, Themes).
#[test]
fn every_spec_theme_is_offered_with_its_colors_and_style() {
    use palette::{Palette, Preset, Shade, Stroke};
    let dir = spec("tokens/themes");
    let mut ids: Vec<String> = fs::read_dir(&dir)
        .unwrap()
        .map(|e| {
            e.unwrap()
                .file_name()
                .to_string_lossy()
                .trim_end_matches(".tokens.json")
                .to_string()
        })
        .collect();
    ids.sort();
    let mut offered: Vec<String> = Preset::ALL
        .iter()
        .filter(|p| **p != Preset::Default)
        .map(|p| {
            serde_json::to_value(p)
                .unwrap()
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect();
    offered.sort();
    assert_eq!(offered, ids, "Preset::ALL against tokens/themes/");
    for p in Preset::ALL.into_iter().filter(|p| *p != Preset::Default) {
        let id = serde_json::to_value(p).unwrap();
        let file = load(&format!(
            "tokens/themes/{}.tokens.json",
            id.as_str().unwrap()
        ));
        for (shade, key) in [(Shade::Dark, "dark"), (Shade::Light, "light")] {
            let Some(colors) = file.get(key) else {
                continue;
            };
            let pal = Palette::new(p, shade, &Default::default());
            let tok = |path: &str| {
                path.split('.').fold(&colors["color"], |v, k| &v[k])["$value"]
                    .as_str()
                    .unwrap()
                    .to_string()
            };
            for (c, k) in [
                (pal.bg, "surface.background"),
                (pal.accent, "surface.accent"),
                (pal.accent_text, "surface.accent-text"),
                (pal.loss, "loss"),
            ] {
                assert_eq!(String::from(c), tok(k), "{id} {key} {k}");
            }
        }
        let st = Palette::new(p, Shade::Dark, &Default::default()).style;
        let num = |k: &str| file["style"][k]["$value"].as_f64().unwrap() as f32;
        assert_eq!(st.line_width, num("line-width"), "{id}");
        assert_eq!(st.fill_opacity, num("fill-opacity"), "{id}");
        assert_eq!(st.glow, num("glow"), "{id}");
        assert_eq!(st.corner_radius, num("corner-radius"), "{id}");
        assert_eq!(st.border_width, num("border-width"), "{id}");
        assert_eq!(
            st.monospace,
            file["style"]["font"]["$value"] == "monospace",
            "{id}"
        );
        let dashed = |s: Stroke| match s {
            Stroke::Solid => "solid",
            Stroke::Dashed => "dashed",
            Stroke::Dotted => "dotted",
        };
        assert_eq!(
            dashed(st.stroke(model::Section::Memory)),
            file["style"]["stroke"]["memory"]["$value"],
            "{id}"
        );
    }
}

#[test]
fn fixtures_match_the_spec_scenarios() {
    for s in fixtures::all() {
        let want = load(&format!("fixtures/scenarios/{}.json", s.name));
        let got = json!({
            "name": s.name, "caption": s.caption, "interval_s": 1, "normalized": true,
            "cpu": s.cpu, "memory": s.memory, "disk": s.disk, "down": s.down, "up": s.up, "rtt": s.rtt,
        });
        // f32 series round-trip through JSON as f64, so compare after the same trip.
        let got: Value = serde_json::from_str(&got.to_string()).unwrap();
        assert_eq!(got, want, "fixtures/scenarios/{}", s.name);
    }
}

#[test]
fn history_timing() {
    use std::time::Duration;
    for c in load("vectors/history/timing.json")["cases"]
        .as_array()
        .unwrap()
    {
        let start = c["start"].as_f64().unwrap();
        let interval = Duration::from_secs_f64(c["interval_s"].as_f64().unwrap());
        let (mut due, mut end) = (0.0f64, 0.0f64);
        for (d, want) in c["durations_s"]
            .as_array()
            .unwrap()
            .iter()
            .zip(c["expected"].as_array().unwrap())
        {
            let begin = due.max(end);
            let at = (start + begin).floor() as u64;
            assert!(
                (start + begin - want["start"].as_f64().unwrap()).abs() < 1e-6,
                "{}: round at {begin}",
                c["name"]
            );
            assert_eq!(at, want["at"].as_u64().unwrap(), "{}", c["name"]);
            end = begin + d.as_f64().unwrap();
            due = probe::next_round(interval, Duration::from_secs_f64(begin)).as_secs_f64();
        }
    }
}

fn results(v: &Value) -> Vec<(u64, Option<f32>)> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|r| (r["at"].as_u64().unwrap(), opt(&r["rtt_ms"])))
        .collect()
}

fn pauses(v: &Value) -> Vec<Pause> {
    v.as_array()
        .map(|a| {
            a.iter()
                .map(|p| Pause {
                    begin: p["begin"].as_f64().unwrap(),
                    end: p["end"].as_f64().unwrap(),
                })
                .collect()
        })
        .unwrap_or_default()
}

fn paused_json(a: &Archive) -> Value {
    json!(
        a.paused
            .iter()
            .map(|(m, s)| json!({"m": m, "paused_s": s}))
            .collect::<Vec<_>>()
    )
}

fn rows_json(a: &Archive) -> Value {
    json!(
        a.rows
            .iter()
            .map(|(m, r)| {
                let mut j = row_json(r);
                j["m"] = json!(m);
                j
            })
            .collect::<Vec<_>>()
    )
}

/// An Archive given as Rows built from their values, plus Paused seconds per step.
fn archive(step: u64, rows: &Value, paused: &Value) -> Archive {
    let rows: Vec<(u64, Row)> = rows.as_array().map_or(vec![], |rs| {
        rs.iter()
            .map(|r| {
                let vs: Vec<Option<f32>> =
                    r["values"].as_array().unwrap().iter().map(opt).collect();
                (r["m"].as_u64().unwrap(), Row::of(&vs))
            })
            .collect()
    });
    let paused = paused.as_array().map_or(vec![], |ps| {
        ps.iter()
            .map(|p| (p["m"].as_u64().unwrap(), p["paused_s"].as_f64().unwrap()))
            .collect()
    });
    let mut a = Archive { step, rows, paused };
    // Vectors list Rows in any order; an Archive keeps them ascending.
    a.rows.sort_by_key(|r| r.0);
    a.paused.sort_by_key(|p| p.0);
    a
}

#[test]
fn history_rounds() {
    for c in load("vectors/history/rounds.json")["cases"]
        .as_array()
        .unwrap()
    {
        let ps = pauses(&c["pauses"]);
        let recorded: Vec<u64> = c["rounds"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| {
                !history::pause::cut(
                    r["start"].as_f64().unwrap(),
                    r["end"].as_f64().unwrap(),
                    &ps,
                )
            })
            .map(|r| r["start"].as_f64().unwrap().floor() as u64)
            .collect();
        assert_eq!(
            json!(recorded),
            c["expected"],
            "history/rounds {}",
            c["name"]
        );
    }
}

#[test]
fn history_raw() {
    let v = load("vectors/history/raw.json");
    for c in v["retention"].as_array().unwrap() {
        let (now, raw_s) = (c["now"].as_u64().unwrap(), c["raw_s"].as_u64().unwrap());
        let kept: Vec<u64> = c["ats"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a.as_u64().unwrap())
            .filter(|at| history::pause::raw_keeps(*at, now, raw_s))
            .collect();
        assert_eq!(json!(kept), c["expected"], "history/raw {}", c["name"]);
    }
    for c in v["kill"].as_array().unwrap() {
        let p = Pause::at_launch(
            c["newest_at"].as_u64(),
            c["launch"].as_f64().unwrap(),
            c["settle_s"].as_f64().unwrap(),
        );
        assert_eq!(
            json!({"begin": p.begin, "end": p.end}),
            c["expected"],
            "history/raw {}",
            c["name"]
        );
    }
}

#[test]
fn history_launch() {
    for c in load("vectors/history/launch.json")["cases"]
        .as_array()
        .unwrap()
    {
        let newest = c["records"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["at"].as_u64().unwrap())
            .max();
        let p = Pause::at_launch(
            newest,
            c["launch"].as_f64().unwrap(),
            c["settle_s"].as_f64().unwrap(),
        );
        assert_eq!(
            json!({"begin": p.begin, "end": p.end}),
            c["expected"],
            "history/launch {}",
            c["name"]
        );
    }
}

#[test]
fn history_wake() {
    for c in load("vectors/history/wake.json")["cases"]
        .as_array()
        .unwrap()
    {
        let (at, settle_s) = (c["at"].as_f64().unwrap(), c["settle_s"].as_f64().unwrap());
        let wake_delay_s = c["wake_delay_s"].as_f64().unwrap();
        let resume = match c["event"].as_str().unwrap() {
            "wake" => Resume::Wake,
            "rest_end" => Resume::RestEnd,
            "launch" => Resume::Launch {
                at_sign_in: c["at_sign_in"].as_bool().unwrap(),
            },
            e => panic!("history/wake: unknown event {e}"),
        };
        let lasts_s = resume.pause_s(settle_s, wake_delay_s);
        let p = match resume {
            Resume::Launch { .. } => Pause::at_launch(
                c["records"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|r| r["at"].as_u64().unwrap())
                    .max(),
                at,
                lasts_s,
            ),
            _ => Pause {
                begin: c["begin"].as_f64().unwrap(),
                end: at + lasts_s,
            },
        };
        assert_eq!(
            json!({"begin": p.begin, "end": p.end}),
            c["expected"],
            "history/wake {}",
            c["name"]
        );
    }
}

#[test]
fn history_link_settle() {
    for c in load("vectors/history/link-settle.json")["cases"]
        .as_array()
        .unwrap()
    {
        let changes: Vec<f64> = c["changes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_f64().unwrap())
            .collect();
        let settles = history::pause::link_settle(&changes, c["settle_s"].as_f64().unwrap());
        let recorded: Vec<u64> = c["rounds"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| {
                !history::pause::cut(
                    r["start"].as_f64().unwrap(),
                    r["end"].as_f64().unwrap(),
                    &settles,
                )
            })
            .map(|r| r["start"].as_f64().unwrap().floor() as u64)
            .collect();
        assert_eq!(
            json!(recorded),
            c["expected"],
            "history/link-settle {}",
            c["name"]
        );
    }
}

#[test]
fn history_rows() {
    let v = load("vectors/history/rows.json");
    let g = history::archive::grace_s(v["timeout_ms"].as_u64().unwrap());
    let (res, ps) = (results(&v["results"]), pauses(&v["pauses"]));
    let step = v["step_s"].as_u64().unwrap();
    for c in v["checks"].as_array().unwrap() {
        let now = c["now"].as_u64().unwrap();
        let a1 = Archive::from_raw(&res, &ps, step, now, g);
        assert_eq!(
            exact(rows_json(&a1)),
            exact(c["rows"].clone()),
            "history/rows at {now}"
        );
        assert_eq!(
            paused_json(&a1),
            c["paused"],
            "history/rows paused at {now}"
        );
    }
}

#[test]
fn history_archives() {
    let v = load("vectors/history/archives.json");
    let steps: Vec<u64> = limits_archives().iter().map(|a| a.step_s).collect();
    let a1 = archive(steps[0], &v["a1"], &v["a1_paused"]);
    let a2 = a1.merge(steps[1]);
    let a3 = a2.merge(steps[2]);
    let e = &v["expected"];
    for (name, a) in [("a2", &a2), ("a3", &a3)] {
        assert_eq!(
            exact(rows_json(a)),
            exact(e[name].clone()),
            "history/archives {name}"
        );
        assert_eq!(
            paused_json(a),
            e[&format!("{name}_paused")],
            "history/archives {name} paused"
        );
    }
    for c in v["retention"].as_array().unwrap() {
        let mut a = Archive {
            step: c["step_s"].as_u64().unwrap(),
            rows: c["ms"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| (m.as_u64().unwrap(), Row::of(&[Some(1.0)])))
                .collect(),
            paused: vec![],
        };
        a.retain(c["now"].as_u64().unwrap(), c["rows"].as_u64().unwrap());
        let kept: Vec<u64> = a.rows.iter().map(|r| r.0).collect();
        assert_eq!(json!(kept), c["expected"], "history/archives {}", c["name"]);
    }
}

fn limits_archives() -> Vec<config::defaults::ArchiveDefaults> {
    config::defaults::get().history.archives
}

fn range(name: &str) -> Range {
    match name {
        "1m" => Range::Min1,
        "15m" => Range::Min15,
        "1h" => Range::Hour,
        "24h" => Range::Day,
        "7d" => Range::Week,
        "all" => Range::All,
        _ => panic!("unknown range {name}"),
    }
}

#[test]
fn history_ranges() {
    let steps: Vec<u64> = limits_archives().iter().map(|a| a.step_s).collect();
    for r in load("vectors/history/ranges.json")["ranges"]
        .as_array()
        .unwrap()
    {
        let name = r["range"].as_str().unwrap();
        let got = range(name);
        let source = match got.source() {
            Source::Raw => "raw",
            Source::A1 => "a1",
            Source::A2 => "a2",
            Source::A3 => "a3",
        };
        assert_eq!(
            json!({"range": name, "source": source, "span_s": got.span_s(), "width_s": got.width_s()}),
            *r,
            "history/ranges {name}"
        );
        // A range drawn from an Archive has its step as point width.
        if let Some(i) = ["a1", "a2", "a3"].iter().position(|s| *s == source) {
            assert_eq!(got.width_s(), steps[i], "history/ranges {name} step");
        }
    }
}

fn point_json(p: &GraphPoint) -> Value {
    json!({
        "at": p.at,
        "loss": p.loss,
        "provisional": p.provisional,
        "state": match p.state { State::Value => "value", State::Lost => "lost", State::Paused => "paused" },
        "value": p.value.map(bits_json),
    })
}

fn graph_case(file: &str, v: &Value, c: &Value) -> Vec<GraphPoint> {
    let steps: Vec<u64> = limits_archives().iter().map(|a| a.step_s).collect();
    let a1 = archive(steps[0], &c["a1"], &c["a1_paused"]);
    let a2 = archive(steps[1], &c["a2"], &c["a2_paused"]);
    let a3 = archive(steps[2], &c["a3"], &c["a3_paused"]);
    let raw = if c["results"].is_array() {
        results(&c["results"])
    } else if c["raw"].is_array() {
        results(&c["raw"])
    } else {
        vec![]
    };
    let ps = pauses(&c["pauses"]);
    let src = Sources {
        raw: &raw,
        pauses: &ps,
        archives: [&a1, &a2, &a3],
        g: history::archive::grace_s(v["timeout_ms"].as_u64().unwrap()),
    };
    let agg = model::Aggregate::ALL
        .into_iter()
        .find(|a| a.label() == v["aggregate"].as_str().unwrap())
        .unwrap_or_else(|| panic!("{file}: aggregate"));
    let r = c["range"].as_str().map_or(Range::All, range);
    history::range::graph(r, c["now"].as_u64().unwrap(), &src, agg)
}

fn assert_points(got: &[GraphPoint], want: &Value, what: &str) {
    let want = want.as_array().unwrap();
    assert_eq!(got.len(), want.len(), "{what}: point count");
    for (g, w) in got.iter().zip(want) {
        let mut gj = point_json(g);
        let (gl, wl) = (gj["loss"].take(), &w["loss"]);
        let mut wj = w.clone();
        wj["loss"] = Value::Null;
        assert_eq!(exact(gj), exact(wj), "{what}: point at {}", g.at);
        match (gl.as_f64(), wl.as_f64()) {
            (Some(a), Some(b)) => assert!((a - b).abs() < 1e-9, "{what}: loss at {}", g.at),
            (a, b) => assert_eq!(a, b, "{what}: loss at {}", g.at),
        }
    }
}

#[test]
fn history_graphs() {
    for (file, v) in vectors("history") {
        if !file.starts_with("graph-") || file == "graph-all.json" {
            continue;
        }
        for c in v["cases"].as_array().unwrap() {
            let got = graph_case(&file, &v, c);
            assert_points(
                &got,
                &c["expected"],
                &format!("history/{file} {}", c["name"]),
            );
        }
    }
}

#[test]
fn history_graph_all() {
    let v = load("vectors/history/graph-all.json");
    let got = graph_case("graph-all.json", &v, &v);
    let oldest = v["a3"][0]["m"].as_u64().unwrap();
    let k = history::range::all_k(oldest, v["now"].as_u64().unwrap());
    assert_eq!(json!(k), v["expected"]["k"], "history/graph-all k");
    assert_points(&got, &v["expected"]["points"], "history/graph-all");
}

#[test]
fn rtt_whole_ms() {
    for c in load("vectors/rtt/whole-ms.json")["cases"]
        .as_array()
        .unwrap()
    {
        let d = std::time::Duration::from_secs_f64(c["measured_ms"].as_f64().unwrap() / 1000.0);
        assert_eq!(
            probe::rtt_ms(d) as f64,
            c["rtt_ms"].as_f64().unwrap(),
            "{c}"
        );
    }
}

#[test]
fn probe_url_normalize() {
    let dns_name = config::defaults::get().dns_query_name;
    let v = load("vectors/probe-url/normalize.json");
    for c in v["cases"].as_array().unwrap() {
        let url = c["url"].as_str().unwrap();
        let got = Probe::parse_with(url, &dns_name)
            .ok()
            .map(|p| p.to_string());
        assert_eq!(
            json!(got),
            c["expected"],
            "probe-url/normalize: {url} ({})",
            c["why"]
        );
    }
}

#[test]
fn hop_display() {
    for (name, v) in vectors("hop-display") {
        let hops: Vec<(u8, bool)> = v["hops"]
            .as_array()
            .unwrap()
            .iter()
            .map(|h| (h["ttl"].as_u64().unwrap() as u8, h["addr"].is_null()))
            .collect();
        let got: Vec<Value> = model::fold_silent_hops(&hops)
            .into_iter()
            .map(|l| match l {
                model::HopLine::Hop(i) => json!({ "ttl": hops[i].0 }),
                model::HopLine::Silent { from, to } => json!({ "from": from, "to": to }),
            })
            .collect();
        assert_eq!(json!(got), v["expected"], "hop-display/{name}");
    }
}

#[test]
fn records() {
    for (name, v) in vectors("records") {
        for case in v["cases"].as_array().unwrap() {
            let j = &case["json"];
            let label = format!("records/{name} {}", case["name"]);
            let (got, csv) = match j["record"].as_str().unwrap() {
                "result" | "skipped" => {
                    let r = records::Result::from_json(j).expect(&label);
                    (r.json(), Some(r.csv()))
                }
                "verdict" => {
                    let findings: Vec<records::Finding> = j["findings"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|f| records::Finding {
                            rule: f["rule"].as_str().map(Into::into),
                            domain: f["domain"].as_str().unwrap().into(),
                            severity: f["severity"].as_str().unwrap().into(),
                            headline: f["headline"].as_str().unwrap().into(),
                        })
                        .collect();
                    let at = records::At::parse(j["at"].as_str().unwrap()).unwrap();
                    (Value::Object(records::verdict(at, &findings)), None)
                }
                "row" => {
                    let s = |k: &str| j[k].as_str().map(String::from);
                    let f = |k: &str| j[k].as_f64();
                    let r = records::Row {
                        key: s("key").unwrap(),
                        interface: s("interface"),
                        gateway: s("gateway"),
                        archive: s("archive").unwrap(),
                        start: records::At::parse(j["start"].as_str().unwrap()).unwrap().ms / 1000,
                        step_s: j["step_s"].as_u64().unwrap(),
                        n: j["n"].as_u64().unwrap(),
                        lost: j["lost"].as_u64(),
                        sum: f("sum").unwrap(),
                        min: f("min").unwrap_or(0.0),
                        max: f("max").unwrap_or(0.0),
                        avg: f("avg"),
                        p50: f("p50"),
                        p95: f("p95"),
                        p99: f("p99"),
                    };
                    (r.json(), Some(r.csv()))
                }
                other => panic!("{label}: unknown record {other}"),
            };
            assert_eq!(got, records::normalized(j), "{label}");
            if let Some(want) = case["csv"].as_str() {
                assert_eq!(csv.as_deref(), Some(want), "{label}");
            }
        }
        if let Some(h) = v["header"].as_str() {
            let cols = if name.starts_with("row") {
                records::ROW_COLUMNS.join(",")
            } else {
                records::RESULT_COLUMNS.join(",")
            };
            assert_eq!(cols + "\n", h, "records/{name} header");
        }
    }
}

#[test]
fn path() {
    use verdict::path;
    let stat = |v: &Value| path::Stat {
        rtt_ms: v["rtt_ms"].as_f64().map(|r| r as f32),
        loss: v["loss"].as_f64().unwrap() as f32,
    };
    let kind = |k: path::Kind| match k {
        path::Kind::Device => "device",
        path::Kind::Gateway => "gateway",
        path::Kind::Isp => "isp",
        path::Kind::Target => "target",
    };
    let severity = |s: verdict::Severity| match s {
        verdict::Severity::Ok => "ok",
        verdict::Severity::Warn => "warn",
        verdict::Severity::Crit => "crit",
    };
    for (name, v) in vectors("path") {
        let hops: Option<Vec<path::Hop>> = v["hops"].as_array().map(|hs| {
            hs.iter()
                .map(|h| path::Hop {
                    ttl: h["ttl"].as_u64().unwrap() as u8,
                    addr: h["addr"].as_str().map(|a| a.parse().unwrap()),
                    loss: h["loss"].as_f64().unwrap() as f32,
                    avg_ms: h["avg_ms"].as_f64().map(|r| r as f32),
                })
                .collect()
        });
        let gateway = (!v["gateway"].is_null()).then(|| stat(&v["gateway"]));
        let got = path::stops(gateway, stat(&v["target"]), hops.as_deref());
        let want = v["expected"].as_array().unwrap();
        assert_eq!(got.len(), want.len(), "path/{name} stops");
        for (g, w) in got.iter().zip(want) {
            let label = format!("path/{name} {}", w["stop"]);
            assert_eq!(kind(g.kind), w["stop"], "{label}");
            assert_eq!(severity(g.severity), w["severity"], "{label} severity");
            assert_eq!(
                g.hop.map(|h| h.ttl as u64),
                w["ttl"].as_u64(),
                "{label} ttl"
            );
            let close = |a: Option<f32>, b: Option<f64>| match (a, b) {
                (None, None) => true,
                (Some(a), Some(b)) => (a as f64 - b).abs() <= 0.01,
                _ => false,
            };
            assert!(
                close(g.stat.and_then(|s| s.rtt_ms), w["rtt_ms"].as_f64()),
                "{label} rtt"
            );
            assert!(
                close(g.stat.map(|s| s.loss), w["loss"].as_f64()),
                "{label} loss"
            );
        }
    }
}
