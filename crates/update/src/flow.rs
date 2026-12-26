//! The order an update runs in, and whose result wins when a click and the daily check overlap
//! (ADR 0054). GitHub and Windows Installer are behind [`Ports`], so every order is testable.

use crate::{Checked, Offer, Stage, Step};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread::JoinHandle,
};

/// What the flow needs from outside.
pub trait Ports: Send + Sync {
    /// Unix seconds.
    fn now(&self) -> u64;
    /// The last check, as an earlier run saved it.
    fn load(&self) -> Checked;
    fn save(&self, checked: &Checked);
    /// The newest release to offer, if any.
    fn check(&self, prereleases: bool) -> Result<Option<Offer>, String>;
    /// Downloads and checks the MSI; `step` returning false cancels it.
    fn download(
        &self,
        offer: &Offer,
        step: &mut dyn FnMut(Step) -> bool,
    ) -> Result<PathBuf, String>;
    /// Hands the MSI to Windows Installer and waits for it. An install that works closes this
    /// program first, so a return says why it is still running.
    fn install(&self, msi: &Path) -> String;
}

struct State {
    checked: Checked,
    step: Step,
    cancel: bool,
    /// Checks started, and the newest one whose result was kept.
    started: u64,
    kept: u64,
    /// The prerelease choice of the newest check this run.
    asked: Option<bool>,
}

pub struct Flow {
    ports: Box<dyn Ports>,
    state: Mutex<State>,
}

/// What the Panel shows of the flow.
pub struct Now {
    pub offer: Option<Offer>,
    pub step: Step,
    /// When the last check was, 0 for never.
    pub checked_at: u64,
}

type Redraw = Box<dyn Fn() + Send>;

impl Flow {
    pub fn new(ports: impl Ports + 'static) -> Arc<Flow> {
        let state = Mutex::new(State {
            checked: ports.load(),
            step: Step::Idle,
            cancel: false,
            started: 0,
            kept: 0,
            asked: None,
        });
        Arc::new(Flow {
            ports: Box::new(ports),
            state,
        })
    }

    /// Where it stands, offering only what is newer than `current`.
    pub fn now(&self, current: &str) -> Now {
        let s = self.state.lock().unwrap();
        Now {
            offer: s.checked.newer_than(current).cloned(),
            step: s.step.clone(),
            checked_at: s.checked.at,
        }
    }

    /// The background's turn: asks GitHub on this run's first turn, when a check is due, or when
    /// the prerelease choice changed. A click has priority: while one works this does nothing.
    pub fn background(&self, prereleases: bool) {
        {
            let s = self.state.lock().unwrap();
            let wanted = s.checked.due(self.ports.now()) || s.asked != Some(prereleases);
            if !wanted || s.step.busy() {
                return;
            }
        }
        let (ticket, found) = self.ask(prereleases);
        let mut s = self.state.lock().unwrap();
        if s.step.busy() || !self.keep(&mut s, ticket, prereleases, &found) {
            return;
        }
        // Why an install failed stays until the user acts on it.
        if !matches!(
            s.step,
            Step::Failed {
                during: Stage::Install,
                ..
            }
        ) {
            s.step = match found {
                Ok(_) => Step::Idle,
                Err(error) => failed(Stage::Check, error),
            };
        }
    }

    /// Check for updates: offers a newer release without installing it. `None` if the flow is
    /// already working. `redraw` is called after each step.
    pub fn check(
        self: &Arc<Self>,
        prereleases: bool,
        redraw: impl Fn() + Send + 'static,
    ) -> Option<JoinHandle<()>> {
        self.click(Box::new(redraw), move |flow, _| {
            match flow.newest(prereleases) {
                Err(e) => failed(Stage::Check, e),
                Ok(None) => Step::Newest,
                Ok(Some(_)) => Step::Idle,
            }
        })
    }

    /// Update and restart. Asks GitHub first, since the offer shown may be a day old and
    /// superseded, then downloads, checks and installs. `None` if the flow is already working.
    pub fn install(
        self: &Arc<Self>,
        prereleases: bool,
        redraw: impl Fn() + Send + 'static,
    ) -> Option<JoinHandle<()>> {
        self.click(Box::new(redraw), move |flow, redraw| {
            let offer = match flow.newest(prereleases) {
                Err(e) => {
                    return failed(
                        Stage::Install,
                        format!("Couldn't check for the newest release: {e}"),
                    );
                }
                Ok(None) => return Step::Newest,
                Ok(Some(offer)) => offer,
            };
            let downloaded = flow.ports.download(&offer, &mut |step| {
                let mut s = flow.state.lock().unwrap();
                s.step = step;
                let go = !s.cancel;
                drop(s);
                redraw();
                go
            });
            {
                let mut s = flow.state.lock().unwrap();
                if s.cancel {
                    return Step::Idle;
                }
                if downloaded.is_ok() {
                    s.step = Step::Installing;
                }
            }
            redraw();
            failed(
                Stage::Install,
                match downloaded {
                    Ok(msi) => flow.ports.install(&msi),
                    Err(e) => e,
                },
            )
        })
    }

    /// Stops a download at its next read.
    pub fn cancel(&self) {
        self.state.lock().unwrap().cancel = true;
    }

    /// Runs `work` on its own thread, ending on the step it returns. The first step is set
    /// before this returns, so a second click finds the flow busy.
    fn click(
        self: &Arc<Self>,
        redraw: Redraw,
        work: impl FnOnce(&Flow, &Redraw) -> Step + Send + 'static,
    ) -> Option<JoinHandle<()>> {
        {
            let mut s = self.state.lock().unwrap();
            if s.step.busy() {
                return None;
            }
            s.step = Step::Checking;
            s.cancel = false;
        }
        redraw();
        let flow = self.clone();
        Some(std::thread::spawn(move || {
            let last = work(&flow, &redraw);
            flow.state.lock().unwrap().step = last;
            redraw();
        }))
    }

    /// A click's check, kept.
    fn newest(&self, prereleases: bool) -> Result<Option<Offer>, String> {
        let (ticket, found) = self.ask(prereleases);
        self.keep(&mut self.state.lock().unwrap(), ticket, prereleases, &found);
        found
    }

    /// Asks GitHub without holding the state, and says which check this was.
    fn ask(&self, prereleases: bool) -> (u64, Result<Option<Offer>, String>) {
        let ticket = {
            let mut s = self.state.lock().unwrap();
            s.started += 1;
            s.started
        };
        (ticket, self.ports.check(prereleases))
    }

    /// Keeps and saves a check's result, unless one started later has already been kept.
    fn keep(
        &self,
        s: &mut State,
        ticket: u64,
        prereleases: bool,
        found: &Result<Option<Offer>, String>,
    ) -> bool {
        if ticket < s.kept {
            return false;
        }
        s.kept = ticket;
        s.asked = Some(prereleases);
        s.checked.record(self.ports.now(), found.clone());
        self.ports.save(&s.checked);
        true
    }
}

fn failed(during: Stage, error: String) -> Step {
    Step::Failed { during, error }
}

/// Why the program is still running after `msiexec` ended with `code`.
/// https://learn.microsoft.com/windows/win32/msi/error-codes
pub fn still_running(code: u32, log: &Path) -> String {
    match code {
        0 => "Windows installed it but didn't restart blinkengraphs. Quit it and open it again."
            .into(),
        1641 | 3010 => "Windows needs a restart to finish installing it.".into(),
        1602 => "The install was cancelled.".into(),
        1618 => "Another program is being installed. Try again when that is done.".into(),
        1625 => "This PC's policy doesn't allow the install.".into(),
        _ => format!(
            "Windows Installer stopped with error {code}. The log is {}",
            log.display()
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{Receiver, Sender, channel};

    type Found = Result<Option<Offer>, String>;

    /// GitHub and Windows Installer, answering what a test queued. A check says it has started
    /// and then waits for its answer, so a test decides which of two ends first.
    #[derive(Clone, Default)]
    struct Fake(Arc<Inner>);

    #[derive(Default)]
    struct Inner {
        now: Mutex<u64>,
        saved: Mutex<Vec<Checked>>,
        asked: Mutex<Vec<bool>>,
        answers: Mutex<std::collections::VecDeque<(Sender<()>, Receiver<Found>)>>,
        download: Mutex<Option<Result<PathBuf, String>>>,
        on_download: Mutex<Option<Box<dyn Fn() + Send>>>,
        exit: Mutex<u32>,
    }

    impl Fake {
        /// The next check's start, and where to send its answer.
        fn expect_check(&self) -> (Receiver<()>, Sender<Found>) {
            let (started, on_start) = channel();
            let (answer, on_answer) = channel();
            let mut q = self.0.answers.lock().unwrap();
            q.push_back((started, on_answer));
            (on_start, answer)
        }

        fn answers(&self, found: Found) {
            let (_, answer) = self.expect_check();
            answer.send(found).unwrap();
        }
    }

    impl Ports for Fake {
        fn now(&self) -> u64 {
            *self.0.now.lock().unwrap()
        }
        fn load(&self) -> Checked {
            Checked::default()
        }
        fn save(&self, checked: &Checked) {
            self.0.saved.lock().unwrap().push(checked.clone());
        }
        fn check(&self, prereleases: bool) -> Found {
            self.0.asked.lock().unwrap().push(prereleases);
            let next = self.0.answers.lock().unwrap().pop_front();
            let (started, answer) = next.expect("a check no test expected");
            let _ = started.send(());
            answer.recv().unwrap()
        }
        fn download(
            &self,
            offer: &Offer,
            step: &mut dyn FnMut(Step) -> bool,
        ) -> Result<PathBuf, String> {
            let size = offer.size;
            assert!(step(Step::Downloading { got: 0, size }));
            if let Some(f) = &*self.0.on_download.lock().unwrap() {
                f();
            }
            if !step(Step::Downloading { got: size, size }) {
                return Err("cancelled".into());
            }
            step(Step::Verifying);
            let ready = self.0.download.lock().unwrap().clone();
            ready.unwrap_or(Ok("b.msi".into()))
        }
        fn install(&self, _: &Path) -> String {
            still_running(*self.0.exit.lock().unwrap(), Path::new("install.log"))
        }
    }

    fn offer(version: &str) -> Offer {
        Offer {
            version: version.into(),
            prerelease: false,
            page: String::new(),
            msi: format!("blinkengraphs-{version}-x64.msi"),
            url: String::new(),
            sha256: String::new(),
            size: 10,
            notes: vec![],
        }
    }

    fn flow() -> (Fake, Arc<Flow>) {
        let fake = Fake::default();
        *fake.0.now.lock().unwrap() = 1_000_000;
        (fake.clone(), Flow::new(fake))
    }

    fn step(f: &Flow) -> Step {
        f.now("1.0.0").step
    }

    fn offered(f: &Flow) -> Option<String> {
        f.now("1.0.0").offer.map(|o| o.version)
    }

    #[test]
    fn an_install_that_ends_without_closing_the_program_says_why() {
        let (fake, f) = flow();
        fake.answers(Ok(Some(offer("1.1.0"))));
        *fake.0.exit.lock().unwrap() = 1602;
        let steps = Arc::new(Mutex::new(vec![]));
        let (seen, of) = (steps.clone(), f.clone());
        let redraw = move || seen.lock().unwrap().push(step(&of));
        f.install(false, redraw).unwrap().join().unwrap();
        let last = failed(Stage::Install, "The install was cancelled.".into());
        assert_eq!(
            *steps.lock().unwrap(),
            [
                Step::Checking,
                Step::Downloading { got: 0, size: 10 },
                Step::Downloading { got: 10, size: 10 },
                Step::Verifying,
                Step::Installing,
                last.clone(),
            ]
        );
        assert!(!last.busy(), "the buttons work again");
        fake.answers(Ok(None));
        assert!(f.install(false, || {}).is_some(), "it can be tried again");
    }

    #[test]
    fn an_install_starts_from_the_newest_release_not_the_one_shown() {
        let (fake, f) = flow();
        fake.answers(Ok(Some(offer("1.1.0"))));
        f.background(false);
        assert_eq!(offered(&f).as_deref(), Some("1.1.0"));
        fake.answers(Ok(Some(offer("1.2.0"))));
        f.install(false, || {}).unwrap().join().unwrap();
        assert_eq!(offered(&f).as_deref(), Some("1.2.0"));
        // Without an answer nothing is installed, and the offer stays.
        fake.answers(Err("offline".into()));
        f.install(false, || {}).unwrap().join().unwrap();
        let why = "Couldn't check for the newest release: offline";
        assert_eq!(step(&f), failed(Stage::Install, why.into()));
        assert_eq!(offered(&f).as_deref(), Some("1.2.0"));
    }

    #[test]
    fn a_background_check_that_ends_late_loses_to_a_click() {
        let (fake, f) = flow();
        let (started, slow) = fake.expect_check();
        let background = std::thread::spawn({
            let f = f.clone();
            move || f.background(false)
        });
        started.recv().unwrap();
        fake.answers(Ok(Some(offer("1.2.0"))));
        f.check(true, || {}).unwrap().join().unwrap();
        slow.send(Err("timed out".into())).unwrap();
        background.join().unwrap();
        assert_eq!(offered(&f).as_deref(), Some("1.2.0"));
        assert_eq!(step(&f), Step::Idle, "the click's own step");
        let saved = fake.0.saved.lock().unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].error, None);
    }

    #[test]
    fn a_working_click_is_not_interrupted() {
        let (fake, f) = flow();
        let (started, answer) = fake.expect_check();
        let click = f.check(false, || {}).unwrap();
        started.recv().unwrap();
        assert!(f.check(false, || {}).is_none(), "a second click");
        assert!(f.install(false, || {}).is_none());
        f.background(false);
        assert_eq!(fake.0.asked.lock().unwrap().len(), 1);
        answer.send(Ok(None)).unwrap();
        click.join().unwrap();
        assert_eq!(step(&f), Step::Newest);
    }

    #[test]
    fn cancel_stops_the_download_and_the_next_try_starts_clean() {
        let (fake, f) = flow();
        let of = f.clone();
        *fake.0.on_download.lock().unwrap() = Some(Box::new(move || of.cancel()));
        fake.answers(Ok(Some(offer("1.1.0"))));
        f.install(false, || {}).unwrap().join().unwrap();
        assert_eq!(step(&f), Step::Idle);
        *fake.0.on_download.lock().unwrap() = None;
        *fake.0.download.lock().unwrap() = Some(Err("not signed".into()));
        fake.answers(Ok(Some(offer("1.1.0"))));
        f.install(false, || {}).unwrap().join().unwrap();
        assert_eq!(step(&f), failed(Stage::Install, "not signed".into()));
        // A quiet background check doesn't clear why.
        *fake.0.now.lock().unwrap() += crate::EVERY_SECS;
        fake.answers(Ok(None));
        f.background(false);
        assert_eq!(step(&f), failed(Stage::Install, "not signed".into()));
    }

    #[test]
    fn the_background_checks_at_launch_when_due_and_when_the_choice_changes() {
        let (fake, f) = flow();
        let asked = || fake.0.asked.lock().unwrap().clone();
        fake.answers(Err("offline".into()));
        f.background(false);
        assert_eq!(step(&f), failed(Stage::Check, "offline".into()));
        f.background(false);
        assert_eq!(asked(), [false], "not due");
        *fake.0.now.lock().unwrap() += crate::RETRY_SECS;
        fake.answers(Ok(None));
        f.background(false);
        assert_eq!(step(&f), Step::Idle);
        fake.answers(Ok(None));
        f.background(true);
        assert_eq!(asked(), [false, false, true]);
    }
}
