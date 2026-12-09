//! Pauses: time not measured (spec `rules/history.md`, Pauses).

/// `[begin, end)` in Unix seconds. Machine-wide: every key shares it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pause {
    pub begin: f64,
    pub end: f64,
}

impl Pause {
    /// The Pause a launch finds: from the second after the newest record of any kind in Raw
    /// (a result, a Sample, a mark or a Link change), or from the launch when Raw is empty, to
    /// `pause_s` after launch (`Resume::pause_s`).
    pub fn at_launch(newest_record: Option<u64>, launch: f64, pause_s: f64) -> Pause {
        Pause {
            begin: newest_record.map_or(launch, |at| at as f64 + 1.0),
            end: launch + pause_s,
        }
    }
}

/// What ends a stretch of not measuring.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resume {
    /// The machine woke from sleep.
    Wake,
    /// Resting while idle ended.
    RestEnd,
    Launch {
        at_sign_in: bool,
    },
}

impl Resume {
    /// How long the Pause outlasts the resume. A wake or a launch at sign-in waits the Wake
    /// Delay, measuring nothing, and the Pause ends with it; anything else ends it the settle
    /// time after measuring resumes (spec `rules/history.md`, Pauses).
    pub fn pause_s(self, settle_s: f64, wake_delay_s: f64) -> f64 {
        match self {
            Resume::Wake | Resume::Launch { at_sign_in: true } => wake_delay_s,
            Resume::RestEnd | Resume::Launch { at_sign_in: false } => settle_s,
        }
    }

    /// Whether nothing is measured until the Pause ends.
    pub fn waits(self) -> bool {
        matches!(self, Resume::Wake | Resume::Launch { at_sign_in: true })
    }
}

/// What a Link's appearances and changes at `changes` cut of its own Rounds: the settle time
/// after each. Not Pauses: they belong to one Link and nothing is Paused in History (spec
/// `rules/history.md`, Link settle).
pub fn link_settle(changes: &[f64], settle_s: f64) -> Vec<Pause> {
    changes
        .iter()
        .map(|&c| Pause {
            begin: c,
            end: c + settle_s,
        })
        .collect()
}

/// Whether a Round from `start` to the end of its last Probe falls in any Pause, so it records
/// nothing. One ending exactly as a Pause begins still records.
pub fn cut(start: f64, end: f64, pauses: &[Pause]) -> bool {
    pauses.iter().any(|p| start < p.end && end > p.begin)
}

/// Seconds of `[from, to)` in Pauses, which don't overlap.
pub fn paused_s(pauses: &[Pause], from: f64, to: f64) -> f64 {
    pauses
        .iter()
        .map(|p| (p.end.min(to) - p.begin.max(from)).max(0.0))
        .sum()
}

/// Whether Raw still keeps a result at `at`.
pub fn raw_keeps(at: u64, now: u64, raw_s: u64) -> bool {
    at + raw_s > now
}
