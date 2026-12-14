//! Settling: a rule's Finding shows once it has fired for `sustain_s` and stays, unchanged,
//! until it has not fired for `hold_s` (spec `rules/verdict.md`, Settling; spec ADR 0007).

use std::collections::BTreeMap;

use crate::{FaultDomain, Finding, Rule, Severity};

/// `defaults.json` `verdict`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Timing {
    pub sustain_s: f64,
    pub hold_s: f64,
}

struct Track {
    /// When its unbroken run of firings began; `None` once a run of the rules left it out.
    start: Option<f64>,
    /// When it last fired, and what it gave then.
    last: f64,
    finding: Finding,
    shown: bool,
}

/// What the Verdict shows, from each run of the rules in turn.
#[derive(Default)]
pub struct Settler {
    tracks: BTreeMap<Rule, Track>,
}

impl Settler {
    /// Ends every run and drops every held Finding: after a Pause, or with Diagnostics off.
    pub fn reset(&mut self) {
        self.tracks.clear();
    }

    /// The Verdict shown at `at` (seconds) for the rules' `findings` then.
    pub fn settle(&mut self, at: f64, findings: &[Finding], t: Timing) -> Vec<Finding> {
        let firing: BTreeMap<Rule, &Finding> =
            findings.iter().filter_map(|f| Some((f.rule?, f))).collect();
        for (rule, track) in &mut self.tracks {
            if !firing.contains_key(rule) {
                track.start = None;
            }
        }
        for (&rule, &f) in &firing {
            let track = self.tracks.entry(rule).or_insert_with(|| Track {
                start: None,
                last: at,
                finding: f.clone(),
                shown: false,
            });
            let start = *track.start.get_or_insert(at);
            track.last = at;
            track.finding = f.clone();
            // The OS reports these; they are not measured, so they don't wait.
            let at_once = matches!(rule, Rule::Offline | Rule::CaptivePortal | Rule::Resuming);
            track.shown |= at_once || at - start >= t.sustain_s;
        }
        self.tracks.retain(|rule, track| {
            firing.contains_key(rule) || (track.shown && at - track.last < t.hold_s)
        });
        // A held blocker yields once a rule it stops fires: that network is back.
        self.tracks.retain(|rule, _| {
            firing.contains_key(rule) || !stops(*rule).iter().any(|r| firing.contains_key(r))
        });
        // A blocker showing and firing drops what the rules it stops still hold.
        let blocking: Vec<Rule> = self
            .tracks
            .iter()
            .filter(|(r, tr)| tr.shown && firing.contains_key(r))
            .map(|(r, _)| *r)
            .collect();
        for rule in blocking {
            self.tracks
                .retain(|r, _| firing.contains_key(r) || !stops(rule).contains(r));
        }
        let mut out: Vec<Finding> = self
            .tracks
            .values()
            .filter(|tr| tr.shown)
            .map(|tr| tr.finding.clone())
            .collect();
        // Tracks iterate in id order, so a stable sort leaves ties in it.
        out.sort_by_key(|f| std::cmp::Reverse(f.severity));
        if out.is_empty() {
            out.push(Finding {
                rule: None,
                domain: FaultDomain::Clear,
                severity: Severity::Ok,
                headline: "All clear".into(),
            });
        }
        out
    }
}

/// The rules a showing `rule` keeps from running.
fn stops(rule: Rule) -> &'static [Rule] {
    use Rule::*;
    match rule {
        Offline | Resuming => &[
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
        ],
        CaptivePortal => &[
            Ipv6Broken,
            Ipv4Broken,
            InternetUnreachable,
            IcmpFiltered,
            IspLoss,
            RemoteLoss,
            UploadSaturated,
            Dns,
        ],
        GatewayUnreachable => &[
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
        ],
        _ => &[],
    }
}
