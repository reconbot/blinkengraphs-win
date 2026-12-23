//! Episodes: each rule's stretch in the settled Verdict, kept as recent events (spec
//! `rules/episodes.md`).

use crate::{FaultDomain, Finding, Rule, Severity};

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Episode {
    pub rule: Rule,
    pub domain: FaultDomain,
    /// The worst it showed at.
    pub severity: Severity,
    /// Its headline when it first showed at `severity`.
    pub headline: String,
    /// Unix seconds of the first and last runs it showed.
    pub start: u64,
    pub end: u64,
    pub open: bool,
    /// The Link the Verdict was drawn from at `start`. Not in the vectors.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<model::LinkId>,
}

/// Every Episode kept, in the order they opened.
#[derive(Default)]
pub struct Episodes {
    pub list: Vec<Episode>,
}

impl Episodes {
    /// Episodes as stored. One still open was cut short by a kill, so it closes where it last
    /// showed.
    pub fn restore(mut list: Vec<Episode>) -> Self {
        for e in &mut list {
            e.open = false;
        }
        list.sort_by_key(|e| (e.start, e.rule));
        Self { list }
    }

    /// Takes the Verdict shown at `at`; returns the indexes of the Episodes it changed.
    pub fn observe(
        &mut self,
        at: u64,
        shown: &[Finding],
        link: Option<&model::LinkId>,
    ) -> Vec<usize> {
        let mut changed = Vec::new();
        let mut shown: Vec<(Rule, &Finding)> = shown
            .iter()
            .filter_map(|f| Some((f.rule?, f)))
            .filter(|(r, _)| !matches!(r, Rule::Resuming | Rule::Checking))
            .collect();
        // Episodes opened in the same run go in the id table's order.
        shown.sort_by_key(|(r, _)| *r);
        for (i, e) in self.list.iter_mut().enumerate() {
            if e.open && !shown.iter().any(|(r, _)| *r == e.rule) {
                e.open = false;
                changed.push(i);
            }
        }
        for (rule, f) in shown {
            match self.list.iter().position(|e| e.open && e.rule == rule) {
                Some(i) => {
                    let e = &mut self.list[i];
                    e.end = at;
                    if f.severity > e.severity {
                        e.severity = f.severity;
                        e.headline = f.headline.clone();
                    }
                    changed.push(i);
                }
                None => {
                    self.list.push(Episode {
                        rule,
                        domain: f.domain,
                        severity: f.severity,
                        headline: f.headline.clone(),
                        start: at,
                        end: at,
                        open: true,
                        link: link.cloned(),
                    });
                    changed.push(self.list.len() - 1);
                }
            }
        }
        changed.sort_unstable();
        changed.dedup();
        changed
    }

    /// A Pause ends every open Episode; returns the indexes it closed.
    pub fn pause(&mut self) -> Vec<usize> {
        let mut changed = Vec::new();
        for (i, e) in self.list.iter_mut().enumerate() {
            if e.open {
                e.open = false;
                changed.push(i);
            }
        }
        changed
    }

    /// Drops closed Episodes that ended at or before `oldest`.
    pub fn retain(&mut self, oldest: u64) {
        self.list.retain(|e| e.open || e.end > oldest);
    }

    /// Newest `start` first, as a list shows them.
    pub fn newest(&self, n: usize) -> Vec<Episode> {
        self.list.iter().rev().take(n).cloned().collect()
    }
}
