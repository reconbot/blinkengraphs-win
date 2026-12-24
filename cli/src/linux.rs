//! Linux has no tray, so `status` and `watch` measure for themselves and record nothing
//! (ADR 0052).

use crate::{Cmd, config_file, render, status_json};
use config::Config;
use engine::{Command, Engine, Shared};
use std::{
    io::{IsTerminal, Write},
    sync::MutexGuard,
    thread,
    time::{Duration, Instant},
};
use verdict::{Finding, Outcome, Rule, Step};

/// `status` measures at least this long: a fault must last `verdict.sustain_s` (5 s) before the
/// Verdict names it, and the first Rounds take a moment.
const MEASURE: Duration = Duration::from_secs(8);
/// It goes on this long at most, for a fault that began late.
const LONGEST: Duration = Duration::from_secs(20);

pub fn run(cmd: Cmd) -> Result<(), String> {
    let path = config::dir().join("config.toml");
    match cmd {
        Cmd::Status { json } => {
            let config = config_file(&path)?;
            let live = std::io::stderr().is_terminal();
            if live {
                eprint!("Measuring for about {} seconds…", MEASURE.as_secs());
            }
            let m = Measurement::start(config);
            let status = m.settled();
            if live {
                // Back to the start of the line, and erase it.
                eprint!("\r\x1b[K");
            }
            write_out(&text(&status, json))
        }
        Cmd::Watch { json, every } => {
            let m = Measurement::start(config_file(&path)?);
            let live = !json && std::io::stdout().is_terminal();
            loop {
                thread::sleep(every);
                let text = text(&m.status(), json);
                write_out(&if live {
                    // Home and clear, then redraw in place.
                    format!("\x1b[H\x1b[2J{text}")
                } else if json {
                    text
                } else {
                    format!("\n{text}")
                })?;
            }
        }
        Cmd::Set { set, reset } => {
            let next = config_file(&path)?.with(&set, &reset)?;
            next.save(&path)
                .map_err(|e| format!("{}: {e}", path.display()))?;
            println!("Saved to {}.", path.display());
            Ok(())
        }
        Cmd::Get { keys, json } => {
            write_out(&crate::settings_text(&config_file(&path)?, &keys, json)?)
        }
        Cmd::Version => {
            println!("blinkengraphs {}", model::VERSION);
            Ok(())
        }
        Cmd::Start | Cmd::Restart | Cmd::Quit => Err(
            "there is no background app on Linux; `status` and `watch` measure as they run".into(),
        ),
        Cmd::Update { .. } => Err(
            "this command line doesn't update itself on Linux; download a newer one from \
             https://github.com/reconbot/blinkengraphs-win/releases"
                .into(),
        ),
        Cmd::Probe(_)
        | Cmd::Export(_)
        | Cmd::Series { .. }
        | Cmd::Linkcheck(_)
        | Cmd::Banner
        | Cmd::Help => {
            unreachable!("handled in main")
        }
    }
}

/// The tray's own engine, measuring in this process with its History in memory only.
struct Measurement {
    engine: Engine,
    config: Config,
}

impl Measurement {
    fn start(mut config: Config) -> Self {
        // Nobody is away from a command they just ran.
        config.pause_when_idle = false;
        if let Some(why) = probe::icmp_blocked() {
            eprintln!("blinkengraphs: {why}");
        }
        let m = Self {
            engine: Engine::start(config.clone(), None, false, || {}, Box::new(|| false)),
            config,
        };
        // Rounds sent while a launch settles are dropped, and a slow Probe's next is a minute
        // off: the Captive-portal member's. Starting the Probes again sends each one now.
        while m
            .shared()
            .history
            .pause_end()
            .is_some_and(|t| t > model::now_f64())
        {
            thread::sleep(Duration::from_millis(50));
        }
        m.engine
            .send(Command::Reconfigure(Box::new(m.config.clone())));
        m
    }

    fn shared(&self) -> MutexGuard<'_, Shared> {
        self.engine.shared.lock().unwrap()
    }

    /// The status once there is a Verdict to give.
    fn settled(&self) -> ipc::Status {
        let start = Instant::now();
        loop {
            thread::sleep(Duration::from_millis(100));
            let s = self.shared();
            let ran = start.elapsed();
            if ran >= LONGEST || ran >= MEASURE && settled(&s.findings, &s.walk) {
                drop(s);
                return self.status();
            }
        }
    }

    fn status(&self) -> ipc::Status {
        let s = self.shared();
        let public = s
            .public
            .iter()
            .flat_map(|[v4, v6]| [(false, v4), (true, v6)])
            .map(|(v6, r)| probe::public::line(v6, r).0)
            .collect();
        meters::status(
            &s.history,
            &self.config,
            &s.findings,
            &s.links,
            public,
            s.paused,
            model::now(),
        )
    }
}

/// Whether the Verdict has its answer: it is judging, and it doesn't say All clear while a rule
/// that fires waits out `sustain_s`.
fn settled(findings: &[Finding], walk: &[Step]) -> bool {
    let waiting = matches!(
        findings.first().and_then(|f| f.rule),
        Some(Rule::Checking | Rule::Resuming)
    );
    let clear = findings.iter().all(|f| f.rule.is_none());
    !waiting && !(clear && walk.iter().any(|s| s.outcome == Outcome::Fired))
}

fn text(s: &ipc::Status, json: bool) -> String {
    if json {
        status_json(s) + "\n"
    } else {
        render(s)
    }
}

/// Prints, ending quietly when the reader went away, as `| head` does.
fn write_out(text: &str) -> Result<(), String> {
    let mut out = std::io::stdout().lock();
    match out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => std::process::exit(0),
        r => r.map_err(|e| e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use verdict::{FaultDomain, Severity};

    #[test]
    fn status_waits_for_a_firing_rule_to_show() {
        let finding = |rule| Finding {
            rule,
            domain: FaultDomain::Isp,
            severity: Severity::Warn,
            headline: String::new(),
        };
        let step = |outcome| Step {
            outcome,
            check: "ISP",
            detail: String::new(),
            reads: vec![],
        };
        let clear = [finding(None)];
        assert!(!settled(&[finding(Some(Rule::Resuming))], &[]));
        assert!(!settled(&[finding(Some(Rule::Checking))], &[]));
        assert!(settled(&clear, &[step(Outcome::Passed)]));
        assert!(!settled(&clear, &[step(Outcome::Fired)]));
        assert!(settled(
            &[finding(Some(Rule::IspLoss))],
            &[step(Outcome::Fired)]
        ));
        assert!(settled(&[finding(Some(Rule::Offline))], &[]));
    }
}
