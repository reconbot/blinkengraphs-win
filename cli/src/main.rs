//! `blinkengraphs`: the command line. It starts the tray (`blinkengraphs-tray.exe`) when asked,
//! and asks it over a pipe what it measures (ADR 0024).

#[cfg(windows)]
mod tray;
#[cfg(windows)]
mod updating;

use cli::Cmd as Shared;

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

#[derive(Debug, PartialEq)]
enum Cmd {
    Banner,
    Start,
    Restart,
    Linkcheck(Vec<String>),
    Version,
    Update {
        check: bool,
        yes: bool,
        prerelease: bool,
    },
    Quit,
    Help,
    /// One Linux has too.
    Shared(Shared),
}

fn parse(args: Vec<String>) -> Result<Cmd, String> {
    let mut it = args.into_iter();
    let Some(cmd) = it.next() else {
        return Ok(Cmd::Banner);
    };
    let rest: Vec<String> = it.collect();
    Ok(match cmd.as_str() {
        "start" | "restart" if !rest.is_empty() => {
            return Err(format!("{cmd} takes no arguments\n\n{USAGE}"));
        }
        "start" => Cmd::Start,
        "restart" => Cmd::Restart,
        "linkcheck" => Cmd::Linkcheck(rest),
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
        other => match Shared::parse(other, &rest) {
            Some(shared) => Cmd::Shared(shared.map_err(|e| format!("{e}\n\n{USAGE}"))?),
            None => return Err(format!("unknown command {other}\n\n{USAGE}")),
        },
    })
}

/// What a bare `blinkengraphs` prints first.
fn banner() -> String {
    format!("blinkengraphs {}\n\n{USAGE}\n", model::VERSION)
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
    match cmd {
        Cmd::Update { .. } => true,
        Cmd::Shared(c) => {
            matches!(
                c,
                Shared::Status { json: true }
                    | Shared::Watch { .. }
                    | Shared::Series { json: true, .. }
                    | Shared::Get { json: true, .. }
                    | Shared::Probe(_)
            ) || matches!(c, Shared::Export(e) if e.path.as_deref() == Some("-"))
        }
        _ => false,
    }
}

/// Names the newer release the tray found, on stderr and only for a person at a console:
/// never in a pipe, a redirect or JSON (ADR 0028).
fn notice() {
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
        Cmd::Shared(Shared::Export(e)) => {
            tray::same_version_if_running().and_then(|()| cli::data::export(&e))
        }
        Cmd::Shared(Shared::Probe(o)) => cli::probing::run(o),
        Cmd::Shared(Shared::Series { query, json }) => {
            tray::same_version_if_running().and_then(|()| cli::data::series(&query, json))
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

#[cfg(not(windows))]
fn run(cmd: Cmd) -> i32 {
    let r = match cmd {
        Cmd::Version => {
            println!("blinkengraphs {}", model::VERSION);
            return 0;
        }
        // History reads and probe need no tray.
        Cmd::Shared(Shared::Export(e)) => cli::data::export(&e),
        Cmd::Shared(Shared::Probe(o)) => cli::probing::run(o),
        Cmd::Shared(Shared::Series { query, json }) => cli::data::series(&query, json),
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
        assert!(args("frobnicate").is_err());
        assert_eq!(
            args("status --json"),
            Ok(Cmd::Shared(Shared::Status { json: true }))
        );
        assert!(args("watch --every 0").unwrap_err().contains("usage:"));
    }

    /// `.cargo/config.toml` names both for the shared crates (ADR 0053).
    #[test]
    fn the_shared_crates_take_this_app_s_version_and_overrides() {
        assert!(model::VERSION.starts_with(env!("CARGO_PKG_VERSION")));
        let mode = config::Config::default().appearance.mode;
        assert_eq!(mode, config::Mode::Dark);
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
}
