//! The Verdict's one state and what moves it (spec `rules/verdict-state.md`). Only `Judged` can
//! say "All clear".

use crate::{FaultDomain, Finding, Rule, Settler, Severity, Timing};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum State {
    /// Diagnostics is off: there is no Verdict.
    Off,
    /// In a Pause, its settle time or Wake Delay included; also before measuring starts.
    #[default]
    Paused,
    /// No usable network path, or the adapter `via` names is absent, as the headline says.
    Offline(String),
    /// The path is up and nothing can be judged yet.
    Checking,
    /// The rules decide.
    Judged,
}

impl State {
    /// The state's own Finding, shown above the rules'.
    fn finding(&self) -> Option<Finding> {
        let (rule, domain, severity, headline) = match self {
            State::Off | State::Judged => return None,
            State::Paused => (
                Rule::Resuming,
                FaultDomain::Paused,
                Severity::Ok,
                "Resuming measurements",
            ),
            State::Offline(headline) => (
                Rule::Offline,
                FaultDomain::Offline,
                Severity::Crit,
                headline.as_str(),
            ),
            State::Checking => (
                Rule::Checking,
                FaultDomain::Checking,
                Severity::Ok,
                "Checking the network",
            ),
        };
        Some(Finding {
            rule: Some(rule),
            domain,
            severity,
            headline: headline.into(),
        })
    }
}

/// What one run of the rules saw.
#[derive(Clone, Debug)]
pub struct Run<'a, L> {
    pub diagnostics_on: bool,
    pub paused: bool,
    /// The Offline headline, when there is no path or no `via` adapter.
    pub offline: Option<String>,
    pub link: L,
    /// A Gateway or Internet member has a result from this Link since the last Pause ended, the
    /// Link changed or the path came back; or the OS reports a captive network; or none of them
    /// is on.
    pub evidence: bool,
    pub firing: &'a [Finding],
}

/// Moves the Verdict between its states and runs Settling inside them. `L` names a Link.
pub struct Machine<L> {
    state: State,
    link: Option<L>,
    settler: Settler,
}

impl<L> Default for Machine<L> {
    fn default() -> Self {
        Self {
            state: State::default(),
            link: None,
            settler: Settler::default(),
        }
    }
}

impl<L: PartialEq> Machine<L> {
    pub fn state(&self) -> &State {
        &self.state
    }

    /// Runs the machine once at `at`, seconds on a clock that only moves forward. Returns the
    /// Verdict shown: empty in `Off`, never otherwise.
    pub fn run(&mut self, at: f64, run: Run<L>, t: Timing) -> Vec<Finding> {
        let evidence = run.evidence && run.offline.is_none();
        let firing: Vec<Finding> = run
            .firing
            .iter()
            .filter(|f| evidence || is_local(f))
            .cloned()
            .collect();
        self.enter(run);
        match self.state {
            State::Off | State::Paused => self.state.finding().into_iter().collect(),
            State::Offline(_) => {
                let settled = self.settler.settle(at, &firing, t);
                self.shown(settled)
            }
            State::Checking | State::Judged => {
                let settled = self.settler.settle(at, &firing, t);
                let pending = firing.iter().any(|f| !is_local(f)) && settled.iter().all(is_local);
                if evidence && !pending {
                    self.state = State::Judged;
                }
                self.shown(settled)
            }
        }
    }

    /// The transitions that don't wait for the rules.
    fn enter(&mut self, run: Run<L>) {
        if !run.diagnostics_on {
            self.state = State::Off;
            self.settler.reset();
        } else if run.paused {
            self.state = State::Paused;
            self.settler.reset();
        } else if let Some(headline) = run.offline {
            self.state = State::Offline(headline);
            self.settler.reset_network();
        } else {
            match self.state {
                State::Off | State::Paused | State::Offline(_) => self.state = State::Checking,
                State::Checking | State::Judged => {
                    let moved = self.link.as_ref() != Some(&run.link);
                    if moved || (self.state == State::Judged && !run.evidence) {
                        self.state = State::Checking;
                        self.settler.reset_network();
                    }
                }
            }
        }
        self.link = Some(run.link);
    }

    /// `settled` under the state's own Finding, which comes first among equals and replaces All
    /// clear.
    fn shown(&self, settled: Vec<Finding>) -> Vec<Finding> {
        let Some(own) = self.state.finding() else {
            return settled;
        };
        let mut out = vec![own];
        out.extend(settled.into_iter().filter(|f| f.rule.is_some()));
        out.sort_by_key(|f| std::cmp::Reverse(f.severity));
        out
    }
}

/// About the machine, not the network. All clear counts as local: it names no network fault.
fn is_local(f: &Finding) -> bool {
    f.rule.is_none_or(Rule::is_local)
}
