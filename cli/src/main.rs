//! `blinkengraphs`: the command line. It starts the tray (`blinkengraphs-tray.exe`) when asked,
//! and asks it over a pipe what it measures (ADR 0024). On Linux there is no tray, and it
//! measures for itself (ADR 0052).

mod data;
#[cfg(target_os = "linux")]
mod linux;
mod probing;
#[cfg(windows)]
mod tray;
#[cfg(windows)]
mod updating;

use ipc::Status;
use std::time::Duration;

#[cfg(not(target_os = "linux"))]
const USAGE: &str = "\
usage: blinkengraphs [command]
       blinken [command]       the same, shorter

  (none)                      this version and help
  start                       start the tray, unless it is already running
  restart                     quit the running tray, whatever its version, and start this one
  status [--json]             what the tray measures now
  watch [--json] [--every S]  status, again every S seconds (default 1) until Ctrl+C
  linkcheck [--label TEXT] [--raw] [--resume [N]]
                              test each network Link (docs/research/08-tailscale.md)
  export [PATH] [--format csv|jsonl] [FILTERS]
                              write stored History to PATH (- is stdout; default a new
                              blinkengraphs-history-<UTC>.csv here)
  series [FILTERS] [--json]   each stored series: resolution, first and last time, rows
                              FILTERS: --since T --until T (T is an age like 24h or 7d, or a
                              UTC date like 2026-12-01T09:30), --series GLOB (repeatable),
                              --resolution 5m|1h|1d
  set --KEY=VALUE ... [--reset=KEY ...]
                              change settings by dotted key (`get` lists them), such as
                              --appearance.theme.dark=dracula --updates.prereleases=true; the running
                              tray applies and saves them, else config.toml changes
  get [KEY ...] [--json]      every setting, or the ones named
  probe [URL ...] [--view graph|hops|both] [--columns LIST] [--interval 1s] [--window 60s]
        [--memory 24h] [--log FILE] [--log-format csv|jsonl] [--count N] [--plain | --json]
                              round trips graphed live, and the hops to each. A Probe is a URL:
                              icmp://host, tcp://host:port, dns://host, dns://system or an
                              http(s):// URL; a bare host is icmp://host. With none, [cli.probe]
                              probes in config.toml, else Diagnostics' and the Probe Groups'.
                              Keys: a add, d remove, Tab view, g graph, h hops, c columns,
                              p pause, q quit. --log appends every reply and hop, after
                              replaying the file's last --memory. Piped, the same records go
                              to stdout; --plain prints lines and a report
  version                     this command line's version, and the running tray's
  update [--check] [--yes] [--prerelease]
                              install a newer release from GitHub after asking; --check only
                              reports it, --yes doesn't ask, --prerelease includes prereleases
                              this once (Settings can include them always)
  quit                        save and close the tray
  help                        this text";

/// What Linux has: no tray to start, quit or keep History (ADR 0052).
#[cfg(target_os = "linux")]
const USAGE: &str = "\
usage: blinkengraphs [command]

  (none)                      this version and help
  status [--json]             measure for a few seconds, then say what is wrong, if anything
  watch [--json] [--every S]  status, measured on and printed every S seconds (default 1) until
                              Ctrl+C
  set --KEY=VALUE ... [--reset=KEY ...]
                              change settings by dotted key (`get` lists them), such as
                              --groups.0.enabled=true, in ~/.config/blinkengraphs/config.toml
  get [KEY ...] [--json]      every setting, or the ones named
  probe [URL ...] [--view graph|hops|both] [--columns LIST] [--interval 1s] [--window 60s]
        [--memory 24h] [--log FILE] [--log-format csv|jsonl] [--count N] [--plain | --json]
                              round trips graphed live, and the hops to each. A Probe is a URL:
                              icmp://host, tcp://host:port, dns://host, dns://system or an
                              http(s):// URL; a bare host is icmp://host. With none, [cli.probe]
                              probes in config.toml, else Diagnostics' and the Probe Groups'.
                              Keys: a add, d remove, Tab view, g graph, h hops, c columns,
                              p pause, q quit. --log appends every reply and hop, after
                              replaying the file's last --memory. Piped, the same records go
                              to stdout; --plain prints lines and a report
  version                     this command line's version
  help                        this text";

#[derive(Debug, PartialEq)]
enum Cmd {
    Banner,
    Start,
    Restart,
    Status {
        json: bool,
    },
    Watch {
        json: bool,
        every: Duration,
    },
    Linkcheck(Vec<String>),
    Export(data::Export),
    Series {
        query: data::Query,
        json: bool,
    },
    Set {
        set: Vec<(String, String)>,
        reset: Vec<String>,
    },
    Get {
        keys: Vec<String>,
        json: bool,
    },
    Probe(probing::Options),
    Version,
    Update {
        check: bool,
        yes: bool,
        prerelease: bool,
    },
    Quit,
    Help,
}

fn parse(args: Vec<String>) -> Result<Cmd, String> {
    let mut it = args.into_iter();
    let Some(cmd) = it.next() else {
        return Ok(Cmd::Banner);
    };
    let rest: Vec<String> = it.collect();
    let flags = |allowed: &[&str]| -> Result<(bool, Option<f64>), String> {
        let (mut json, mut every) = (false, None);
        let mut it = rest.iter();
        while let Some(a) = it.next() {
            match a.as_str() {
                "--json" if allowed.contains(&"--json") => json = true,
                "--every" if allowed.contains(&"--every") => {
                    let v = it.next().and_then(|v| v.parse::<f64>().ok());
                    every = Some(
                        v.filter(|v| *v >= 0.2)
                            .ok_or("--every needs seconds, 0.2 or more")?,
                    );
                }
                other => return Err(format!("unknown argument {other}\n\n{USAGE}")),
            }
        }
        Ok((json, every))
    };
    Ok(match cmd.as_str() {
        "status" => Cmd::Status {
            json: flags(&["--json"])?.0,
        },
        "watch" => {
            let (json, every) = flags(&["--json", "--every"])?;
            Cmd::Watch {
                json,
                every: Duration::from_secs_f64(every.unwrap_or(1.0)),
            }
        }
        "start" | "restart" if !rest.is_empty() => {
            return Err(format!("{cmd} takes no arguments\n\n{USAGE}"));
        }
        "start" => Cmd::Start,
        "restart" => Cmd::Restart,
        "linkcheck" => Cmd::Linkcheck(rest),
        "export" => {
            let (mut path, mut format, mut query) = (None, None, data::Query::default());
            let mut it = rest.iter();
            while let Some(a) = it.next() {
                if a == "--format" {
                    format = Some(match it.next().map(String::as_str) {
                        Some("csv") => history::Format::Csv,
                        Some("jsonl") => history::Format::Jsonl,
                        _ => return Err("--format is csv or jsonl".into()),
                    });
                } else if data::QUERY_FLAGS.contains(&a.as_str()) {
                    data::query_flag(&mut query, a, it.next())?;
                } else if path.is_none() && (a == "-" || !a.starts_with('-')) {
                    path = Some(a.clone());
                } else {
                    return Err(format!("unknown argument {a}\n\n{USAGE}"));
                }
            }
            Cmd::Export(data::Export {
                path,
                format,
                query,
            })
        }
        "series" => {
            let (mut json, mut query) = (false, data::Query::default());
            let mut it = rest.iter();
            while let Some(a) = it.next() {
                if a == "--json" {
                    json = true;
                } else if data::QUERY_FLAGS.contains(&a.as_str()) {
                    data::query_flag(&mut query, a, it.next())?;
                } else {
                    return Err(format!("unknown argument {a}\n\n{USAGE}"));
                }
            }
            Cmd::Series { query, json }
        }
        "set" => {
            let (mut set, mut reset) = (Vec::new(), Vec::new());
            for a in &rest {
                let kv = a
                    .strip_prefix("--")
                    .and_then(|a| a.split_once('='))
                    .filter(|(k, _)| !k.is_empty())
                    .ok_or(format!("{a}: write settings as --key=value\n\n{USAGE}"))?;
                match kv {
                    ("reset", k) => reset.push(k.to_string()),
                    (k, v) => set.push((k.to_string(), v.to_string())),
                }
            }
            if set.is_empty() && reset.is_empty() {
                return Err(format!("set needs --key=value\n\n{USAGE}"));
            }
            Cmd::Set { set, reset }
        }
        "get" => {
            let json = rest.iter().any(|a| a == "--json");
            let keys: Vec<String> = rest.iter().filter(|a| *a != "--json").cloned().collect();
            if let Some(bad) = keys.iter().find(|k| k.starts_with('-')) {
                return Err(format!("unknown argument {bad}\n\n{USAGE}"));
            }
            Cmd::Get { keys, json }
        }
        "probe" => Cmd::Probe(probing::parse(&rest).map_err(|e| format!("{e}\n\n{USAGE}"))?),
        "update" => {
            let (mut check, mut yes, mut prerelease) = (false, false, false);
            for a in &rest {
                match a.as_str() {
                    "--check" => check = true,
                    "--yes" | "-y" => yes = true,
                    "--prerelease" => prerelease = true,
                    other => return Err(format!("unknown argument {other}\n\n{USAGE}")),
                }
            }
            Cmd::Update {
                check,
                yes,
                prerelease,
            }
        }
        "version" | "--version" | "-V" => Cmd::Version,
        "quit" => Cmd::Quit,
        "help" | "--help" | "-h" | "/?" => Cmd::Help,
        other => return Err(format!("unknown command {other}\n\n{USAGE}")),
    })
}

/// `get`'s output: every setting as TOML (or JSON), one value bare, several as `key = value`.
#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
fn settings_text(config: &config::Config, keys: &[String], json: bool) -> Result<String, String> {
    let values: Vec<(String, config::keys::Value)> = if keys.is_empty() {
        vec![(String::new(), config.get("")?)]
    } else {
        keys.iter()
            .map(|k| Ok((k.clone(), config.get(k)?)))
            .collect::<Result<_, String>>()?
    };
    if json {
        let v = if keys.is_empty() {
            serde_json::to_value(&values[0].1)
        } else {
            serde_json::to_value(
                values
                    .iter()
                    .cloned()
                    .collect::<std::collections::BTreeMap<_, _>>(),
            )
        }
        .map_err(|e| e.to_string())?;
        return Ok(format!("{v}\n"));
    }
    Ok(match values.as_slice() {
        [(_, v)] => {
            let s = config::keys::show(v);
            if s.ends_with('\n') { s } else { s + "\n" }
        }
        many => many
            .iter()
            .map(|(k, v)| format!("{k} = {}\n", config::keys::show(v)))
            .collect(),
    })
}

/// What a bare `blinkengraphs` prints first.
fn banner() -> String {
    format!("blinkengraphs {}\n\n{USAGE}\n", model::VERSION)
}

/// `status --json`: the spec's Verdict record, with the rest of the Status beside it
/// (spec `rules/records.md`, Verdict).
#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
fn status_json(s: &Status) -> String {
    let mut v = serde_json::to_value(s).unwrap_or_default();
    if let Some(o) = v.as_object_mut() {
        o.insert("record".into(), "verdict".into());
        o.insert("at".into(), records::At::secs(s.at).rfc3339().into());
    }
    v.to_string()
}

/// `status` as text: the Verdict, each Section, then each Link's Probes.
#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
fn render(s: &Status) -> String {
    let mut out = String::new();
    if s.paused {
        out += "Paused: not measuring while the machine rests\n";
    }
    for f in &s.findings {
        out += &format!("{:<5} {}\n", f.severity.to_uppercase(), f.headline);
    }
    out += "\n";
    for x in &s.sections {
        out += &format!("{:<5} {:<9} {}\n", x.section, x.value, x.detail);
    }
    for l in &s.links {
        out += "\n";
        let name = if l.alias.is_empty() {
            "Probes"
        } else {
            &l.alias
        };
        out += name;
        if !l.kind.is_empty() {
            out += &format!(" ({})", l.kind);
        }
        if l.followed && !l.alias.is_empty() {
            out += ", followed";
        }
        out += "\n";
        if l.probes.is_empty() {
            out += "  no Probe has results yet\n";
        }
        let ms = |v: Option<f32>| v.map_or("–".to_string(), |v| format!("{v:.1} ms"));
        for p in &l.probes {
            if p.denied {
                out += &format!("  {:<34} not sent: refused by a firewall\n", p.probe);
                continue;
            }
            out += &format!(
                "  {:<34} {:>9}  loss {:>3.0}%  baseline {:>9}  jitter {:>8}\n",
                p.probe,
                ms(p.rtt_ms),
                p.loss * 100.0,
                ms(p.baseline_ms),
                ms(p.jitter_ms)
            );
        }
    }
    if !s.public.is_empty() {
        out += &format!("\nPublic address: {}\n", s.public.join("; "));
    }
    out
}

/// The settings in `path`: the defaults if it doesn't exist, an error if it can't be read, so a
/// change never replaces a file someone is still fixing.
#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
fn config_file(path: &std::path::Path) -> Result<config::Config, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => config::Config::parse(&text).map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(config::Config::default()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

fn main() {
    let cmd = match parse(std::env::args().skip(1).collect()) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    let code = match cmd {
        Cmd::Help => {
            println!("{USAGE}");
            0
        }
        Cmd::Banner => {
            print!("{}", banner());
            0
        }
        Cmd::Linkcheck(args) => linkcheck::run(args),
        other => {
            let quiet = notice_is_noise(&other);
            let code = run(other);
            if !quiet {
                notice();
            }
            code
        }
    };
    std::process::exit(code);
}

/// Output a script reads, or a command that already says what it found.
fn notice_is_noise(cmd: &Cmd) -> bool {
    matches!(
        cmd,
        Cmd::Status { json: true }
            | Cmd::Watch { .. }
            | Cmd::Update { .. }
            | Cmd::Series { json: true, .. }
            | Cmd::Get { json: true, .. }
            | Cmd::Probe(_)
    ) || matches!(cmd, Cmd::Export(e) if e.path.as_deref() == Some("-"))
}

/// Names the newer release the tray found, on stderr and only for a person at a console:
/// never in a pipe, a redirect or JSON (ADR 0028).
fn notice() {
    // Nothing looks for releases there (ADR 0052).
    if cfg!(target_os = "linux") {
        return;
    }
    use std::io::IsTerminal;
    if !(std::io::stdout().is_terminal() && std::io::stderr().is_terminal()) {
        return;
    }
    let config = config::Config::read(&config::dir().join("config.toml"));
    if !config.updates.check || update::managed() {
        return;
    }
    if let Some(o) = update::Checked::load().newer_than(model::VERSION) {
        eprintln!(
            "\nblinkengraphs {} is available; run `blinkengraphs update`.",
            o.version
        );
    }
}

#[cfg(windows)]
fn run(cmd: Cmd) -> i32 {
    let r = match cmd {
        Cmd::Update {
            check,
            yes,
            prerelease,
        } => updating::run(check, yes, prerelease),
        Cmd::Export(e) => tray::same_version_if_running().and_then(|()| data::export(&e)),
        Cmd::Probe(o) => probing::run(o),
        Cmd::Series { query, json } => {
            tray::same_version_if_running().and_then(|()| data::series(&query, json))
        }
        other => tray::run(other),
    };
    match r {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("blinkengraphs: {e}");
            1
        }
    }
}

#[cfg(target_os = "linux")]
fn run(cmd: Cmd) -> i32 {
    let r = match cmd {
        Cmd::Probe(o) => {
            if let Some(why) = probe::icmp_blocked() {
                eprintln!("blinkengraphs: {why}");
            }
            probing::run(o)
        }
        // Nothing records History on Linux yet, so these name the file they looked for.
        Cmd::Export(e) => data::export(&e),
        Cmd::Series { query, json } => data::series(&query, json),
        other => linux::run(other),
    };
    match r {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("blinkengraphs: {e}");
            1
        }
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
fn run(cmd: Cmd) -> i32 {
    let r = match cmd {
        Cmd::Version => {
            println!("blinkengraphs {}", model::VERSION);
            return 0;
        }
        // History reads and probe need no tray.
        Cmd::Export(e) => data::export(&e),
        Cmd::Probe(o) => probing::run(o),
        Cmd::Series { query, json } => data::series(&query, json),
        _ => Err("the tray runs only on Windows".to_string()),
    };
    if let Err(e) = r {
        eprintln!("blinkengraphs: {e}");
        return 1;
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &str) -> Result<Cmd, String> {
        parse(s.split_whitespace().map(String::from).collect())
    }

    #[test]
    fn parses_commands() {
        assert_eq!(args(""), Ok(Cmd::Banner));
        assert_eq!(args("start"), Ok(Cmd::Start));
        assert_eq!(args("restart"), Ok(Cmd::Restart));
        assert!(args("start now").is_err());
        assert_eq!(args("status --json"), Ok(Cmd::Status { json: true }));
        assert_eq!(
            args("watch --every 5"),
            Ok(Cmd::Watch {
                json: false,
                every: Duration::from_secs(5)
            })
        );
        assert_eq!(
            args("linkcheck --label x --raw"),
            Ok(Cmd::Linkcheck(vec![
                "--label".into(),
                "x".into(),
                "--raw".into()
            ]))
        );
        assert_eq!(args("--version"), Ok(Cmd::Version));
        assert_eq!(
            args("update --check --prerelease"),
            Ok(Cmd::Update {
                check: true,
                yes: false,
                prerelease: true
            })
        );
        assert_eq!(
            args("update -y"),
            Ok(Cmd::Update {
                check: false,
                yes: true,
                prerelease: false
            })
        );
        assert!(args("update --force").is_err());
        assert_eq!(
            args("set --appearance.theme.dark=dracula --hotkey=Ctrl+Alt+K --reset=updates"),
            Ok(Cmd::Set {
                set: vec![
                    ("appearance.theme.dark".into(), "dracula".into()),
                    ("hotkey".into(), "Ctrl+Alt+K".into())
                ],
                reset: vec!["updates".into()]
            })
        );
        assert!(args("set").is_err());
        assert!(args("set theme=dracula").is_err());
        assert!(args("set --theme").is_err());
        assert_eq!(
            args("get updates.check hotkey --json"),
            Ok(Cmd::Get {
                keys: vec!["updates.check".into(), "hotkey".into()],
                json: true
            })
        );
        assert!(args("get --all").is_err());
        assert_eq!(
            args("export - --format jsonl --since 7d --series icmp://* --series cpu://*"),
            Ok(Cmd::Export(data::Export {
                path: Some("-".into()),
                format: Some(history::Format::Jsonl),
                query: data::Query {
                    since: Some("7d".into()),
                    series: vec!["icmp://*".into(), "cpu://*".into()],
                    ..Default::default()
                },
            }))
        );
        assert_eq!(
            args("export"),
            Ok(Cmd::Export(data::Export {
                path: None,
                format: None,
                query: data::Query::default(),
            }))
        );
        assert!(args("export a.csv b.csv").is_err());
        assert!(args("export --resolution 2m").is_err());
        assert!(args("export --since").is_err());
        assert_eq!(
            args("series --resolution 1h --json"),
            Ok(Cmd::Series {
                query: data::Query {
                    resolution: Some("1h".into()),
                    ..Default::default()
                },
                json: true
            })
        );
        assert!(args("status --every 2").is_err());
        assert!(args("watch --every 0").is_err());
        assert!(args("frobnicate").is_err());
    }

    #[test]
    fn get_prints_values_toml_or_json() {
        let c = config::Config::default();
        let one = |k: &str| settings_text(&c, &[k.into()], false).unwrap();
        assert_eq!(one("updates.check"), "true\n");
        assert_eq!(one("hotkey"), "Ctrl+Alt+B\n");
        assert_eq!(
            settings_text(&c, &["updates.check".into(), "hotkey".into()], false).unwrap(),
            "updates.check = true\nhotkey = Ctrl+Alt+B\n"
        );
        let all = settings_text(&c, &[], false).unwrap();
        assert!(all.contains("[updates]"), "{all}");
        let j: serde_json::Value =
            serde_json::from_str(&settings_text(&c, &["updates".into()], true).unwrap()).unwrap();
        assert_eq!(j["updates"]["prereleases"], false);
        assert!(settings_text(&c, &["nope".into()], false).is_err());
    }

    #[test]
    fn a_bare_run_shows_the_version_then_the_help() {
        let b = banner();
        assert!(
            b.starts_with(&format!("blinkengraphs {}\n\n", model::VERSION)),
            "{b}"
        );
        assert!(b.contains("usage: blinkengraphs [command]"), "{b}");
        assert!(b.contains("status [--json]"), "{b}");
    }

    #[test]
    fn status_json_is_the_verdict_record_and_more() {
        let s = Status {
            at: 1_800_000_000,
            findings: vec![ipc::Finding {
                rule: Some("dns".into()),
                severity: "Warn".into(),
                domain: "Dns".into(),
                headline: "DNS is slow".into(),
            }],
            ..Default::default()
        };
        let v: serde_json::Value = serde_json::from_str(&status_json(&s)).unwrap();
        assert_eq!(v["record"], "verdict");
        assert_eq!(v["at"], "2027-01-15T08:00:00Z");
        assert_eq!(
            v["findings"],
            serde_json::json!([{"rule": "dns", "domain": "Dns", "severity": "Warn", "headline": "DNS is slow"}])
        );
        assert_eq!(v["paused"], false);
        let clear = Status {
            findings: vec![ipc::Finding {
                severity: "Ok".into(),
                domain: "Clear".into(),
                headline: "All clear".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let v: serde_json::Value = serde_json::from_str(&status_json(&clear)).unwrap();
        assert!(v["findings"][0].get("rule").is_none());
    }

    #[test]
    fn renders_status_as_text() {
        let s = Status {
            at: 1,
            paused: false,
            findings: vec![ipc::Finding {
                rule: Some("dns".into()),
                severity: "Warn".into(),
                domain: "Dns".into(),
                headline: "DNS is slow".into(),
            }],
            sections: vec![ipc::SectionStatus {
                section: "CPU".into(),
                value: "18%".into(),
                detail: "CPU 18%  kernel 3%".into(),
            }],
            links: vec![ipc::LinkStatus {
                alias: "Wi-Fi".into(),
                kind: "wifi".into(),
                followed: true,
                probes: vec![
                    ipc::ProbeStatus {
                        probe: "icmp 1.1.1.1".into(),
                        loss: 0.25,
                        rtt_ms: Some(12.34),
                        baseline_ms: Some(10.0),
                        jitter_ms: None,
                        denied: false,
                    },
                    ipc::ProbeStatus {
                        probe: "tcp:443 1.1.1.1".into(),
                        denied: true,
                        ..Default::default()
                    },
                ],
            }],
            public: vec!["203.0.113.9".into()],
        };
        let text = render(&s);
        assert!(text.starts_with("WARN  DNS is slow\n"), "{text}");
        assert!(
            text.contains("CPU   18%       CPU 18%  kernel 3%\n"),
            "{text}"
        );
        assert!(text.contains("Wi-Fi (wifi), followed\n"), "{text}");
        assert!(
            text.contains("12.3 ms  loss  25%  baseline   10.0 ms  jitter        –"),
            "{text}"
        );
        assert!(text.contains("tcp:443 1.1.1.1"), "{text}");
        assert!(text.contains("not sent: refused by a firewall\n"), "{text}");
        assert!(text.ends_with("Public address: 203.0.113.9\n"), "{text}");
    }
}
