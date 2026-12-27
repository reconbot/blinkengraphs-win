//! Where a check or an install started from the Panel stands, and how its progress bar reads
//! (ADR 0044).

/// What the Panel's Try again repeats.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Check,
    Install,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Step {
    #[default]
    Idle,
    /// Asking GitHub for the newest release.
    Checking,
    /// A check found nothing newer.
    Newest,
    Downloading {
        got: u64,
        size: u64,
    },
    /// The download's SHA-256, signature and version checks.
    Verifying,
    /// Windows Installer has the MSI; its own window shows its progress.
    Installing,
    Failed {
        during: Stage,
        error: String,
    },
}

/// A progress bar's state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Bar {
    None,
    /// The end can't be known yet.
    Indeterminate,
    /// Filled this far, 0 to 1.
    Fill(f32),
}

/// The download's share of the bar; the checks after it fill the rest. One bar runs once to
/// the end over every step instead of restarting at each.
/// https://learn.microsoft.com/windows/win32/uxguide/progress-bars
const DOWNLOAD_SHARE: f32 = 0.9;

impl Step {
    /// Working: the Panel offers no second click, only Cancel while [`Step::cancellable`].
    pub fn busy(&self) -> bool {
        matches!(
            self,
            Step::Checking | Step::Downloading { .. } | Step::Verifying | Step::Installing
        )
    }

    /// Nothing is on disk yet, so stopping leaves nothing behind.
    pub fn cancellable(&self) -> bool {
        matches!(self, Step::Checking | Step::Downloading { .. })
    }

    pub fn bar(&self) -> Bar {
        match self {
            Step::Checking => Bar::Indeterminate,
            Step::Downloading { got, size } => {
                let part = if *size == 0 {
                    0.0
                } else {
                    (*got as f64 / *size as f64).clamp(0.0, 1.0) as f32
                };
                Bar::Fill(part * DOWNLOAD_SHARE)
            }
            Step::Verifying => Bar::Fill(DOWNLOAD_SHARE),
            Step::Installing => Bar::Fill(1.0),
            Step::Idle | Step::Newest | Step::Failed { .. } => Bar::None,
        }
    }

    /// The line beside the bar: a verb, an ellipsis, sentence case, no percentage, since the
    /// bar shows it. `version` is the release being installed.
    pub fn label(&self, version: &str) -> Option<String> {
        Some(match self {
            Step::Idle | Step::Failed { .. } => return None,
            Step::Checking => "Checking for updates…".into(),
            Step::Newest => "You're up to date.".into(),
            Step::Downloading { got, size } => {
                format!("Downloading {version}… {} of {}", mb(*got), mb(*size))
            }
            Step::Verifying => format!("Verifying {version}…"),
            // One line in the Panel, which gives a longer one no room (ADR 0050).
            Step::Installing => format!("Installing {version}… blinkengraphs will reopen."),
        })
    }
}

/// Megabytes, one decimal, as Windows Explorer counts them (1024²).
pub fn mb(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / (1u64 << 20) as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_bar_runs_once_from_the_download_to_the_install() {
        let steps = [
            Step::Downloading { got: 0, size: 100 },
            Step::Downloading { got: 50, size: 100 },
            Step::Downloading {
                got: 100,
                size: 100,
            },
            Step::Verifying,
            Step::Installing,
        ];
        let fills: Vec<f32> = steps
            .iter()
            .map(|s| match s.bar() {
                Bar::Fill(f) => f,
                b => panic!("{s:?} drew {b:?}"),
            })
            .collect();
        assert!(fills.windows(2).all(|w| w[0] <= w[1]), "{fills:?}");
        assert_eq!(fills[0], 0.0);
        assert_eq!(fills[4], 1.0);
    }

    #[test]
    fn checking_has_no_known_end() {
        assert_eq!(Step::Checking.bar(), Bar::Indeterminate);
    }

    #[test]
    fn a_download_past_its_size_or_of_none_stays_in_its_share() {
        assert_eq!(Step::Downloading { got: 9, size: 0 }.bar(), Bar::Fill(0.0));
        assert_eq!(
            Step::Downloading {
                got: 200,
                size: 100
            }
            .bar(),
            Bar::Fill(DOWNLOAD_SHARE)
        );
    }

    #[test]
    fn only_working_steps_are_busy() {
        assert!(Step::Checking.busy());
        assert!(Step::Installing.busy());
        assert!(!Step::Newest.busy());
        assert!(
            !Step::Failed {
                during: Stage::Install,
                error: "x".into()
            }
            .busy()
        );
    }

    #[test]
    fn the_download_label_counts_megabytes_not_percent() {
        let s = Step::Downloading {
            got: 3 << 20,
            size: 10 << 20,
        };
        assert_eq!(
            s.label("8.1.0").unwrap(),
            "Downloading 8.1.0… 3.0 MB of 10.0 MB"
        );
    }
}
