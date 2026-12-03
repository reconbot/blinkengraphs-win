//! `blinkengraphs`: the command line. It starts the tray (`blinkengraphs-tray.exe`) when asked,
//! and asks it over a pipe what it measures (ADR 0024).

#[cfg(windows)]
mod tray;

use ipc::Status;
use std::time::Duration;

const USAGE: &str = "\
usage: blinkengraphs [command]

  (none)                      this version and help
  start                       start the tray, unless it is already running
  restart                     quit the running tray, whatever its version, and start this one
  status [--json]             what the tray measures now
  watch [--json] [--every S]  status, again every S seconds (default 1) until Ctrl+C
  linkcheck [--label TEXT] [--raw] [--resume [N]]
                              test each network Link (docs/research/08-tailscale.md)
  version                     this command line's version, and the running tray's
  quit                        save and close the tray
  help                        this text";

#[derive(Debug, PartialEq)]
enum Cmd {
    Banner,
    Start,
    Restart,
    Status { json: bool },
    Watch { json: bool, every: Duration },
    Linkcheck(Vec<String>),
    Version,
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
        "version" | "--version" | "-V" => Cmd::Version,
        "quit" => Cmd::Quit,
        "help" | "--help" | "-h" | "/?" => Cmd::Help,
        other => return Err(format!("unknown command {other}\n\n{USAGE}")),
    })
}

/// What a bare `blinkengraphs` prints first.
fn banner() -> String {
    format!("blinkengraphs {}\n\n{USAGE}\n", model::VERSION)
}

/// `status` as text: the Verdict, each Section, then each Link's Probes.
#[cfg_attr(not(windows), allow(dead_code))]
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
        other => run(other),
    };
    std::process::exit(code);
}

#[cfg(windows)]
fn run(cmd: Cmd) -> i32 {
    match tray::run(cmd) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("blinkengraphs: {e}");
            1
        }
    }
}

#[cfg(not(windows))]
fn run(cmd: Cmd) -> i32 {
    if cmd == Cmd::Version {
        println!("blinkengraphs {}", model::VERSION);
        return 0;
    }
    eprintln!("blinkengraphs: the tray runs only on Windows");
    1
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
        assert!(args("status --every 2").is_err());
        assert!(args("watch --every 0").is_err());
        assert!(args("frobnicate").is_err());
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
    fn renders_status_as_text() {
        let s = Status {
            at: 1,
            paused: false,
            findings: vec![ipc::Finding {
                severity: "warn".into(),
                domain: "dns".into(),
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
                probes: vec![ipc::ProbeStatus {
                    probe: "icmp 1.1.1.1".into(),
                    loss: 0.25,
                    rtt_ms: Some(12.34),
                    baseline_ms: Some(10.0),
                    jitter_ms: None,
                }],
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
        assert!(text.ends_with("Public address: 203.0.113.9\n"), "{text}");
    }
}
