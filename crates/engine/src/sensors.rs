use collect::{AdapterChoice, Collector};
use model::{ProcessRow, Sample};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

/// What the network looks like to the OS, beyond what Probes measure (spec `rules/verdict.md`
/// inputs `path_up`, `via_vpn`, `captive_portal`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Network {
    pub path_up: bool,
    pub via_vpn: bool,
    pub captive_portal: bool,
}

impl Default for Network {
    fn default() -> Self {
        Self {
            path_up: true,
            via_vpn: false,
            captive_portal: false,
        }
    }
}

/// Where the Monitor reads the machine: the OS adapter, or a scripted one in tests.
pub trait Sensors: Send {
    /// None while the counters can't be read yet.
    fn sample(&mut self) -> Option<Sample>;
    fn processes(&mut self, limit: usize) -> Vec<ProcessRow>;
    /// Adapter aliases the user can pin.
    fn adapters(&mut self) -> Vec<String>;
    fn set_adapter(&mut self, a: AdapterChoice);
    fn network(&mut self) -> Network;
    /// Seconds asleep since boot; a jump is a suspend that sent no notice.
    fn slept_s(&mut self) -> f64;
    /// The Links up now, each to be measured on its own (spec `CONTEXT.md`, Link).
    fn links(&mut self) -> Vec<model::Link>;
    /// The latest Public Address reading, IPv4 then IPv6; `None` before the first lookup.
    fn public_address(&mut self) -> Option<[probe::public::Reading; 2]>;
    /// Looks the Public Address up again soon, as after a Link change.
    fn refresh_public(&mut self);
    /// How often to look up each family's Public Address, IPv4 then IPv6; `None` stops it.
    fn set_public_every(&mut self, every: [Option<Duration>; 2]);
    /// The `public://` results since the last call (spec `rules/probe.md`, Results).
    fn public_results(&mut self) -> Vec<model::ProbeResult>;
    /// The Links' adapters, by NET_LUID, whose throughput each Sample also reports.
    fn set_links(&mut self, luids: Vec<u64>);
}

type Public = Mutex<Option<[probe::public::Reading; 2]>>;

/// The OS adapter: performance counters through `collect`, network state through `probe`.
pub struct SystemSensors {
    adapter: AdapterChoice,
    collector: Option<Collector>,
    public: Arc<Public>,
    results: Arc<Mutex<Vec<model::ProbeResult>>>,
    every: Arc<Mutex<[Option<Duration>; 2]>>,
    refresh: Arc<AtomicBool>,
}

impl SystemSensors {
    pub fn new(adapter: AdapterChoice, public_every: [Option<Duration>; 2]) -> Self {
        let public = Arc::new(Mutex::new(None));
        let results = Arc::new(Mutex::new(Vec::new()));
        let every = Arc::new(Mutex::new(public_every));
        let refresh = Arc::new(AtomicBool::new(false));
        let (p, out, e, r) = (
            public.clone(),
            results.clone(),
            every.clone(),
            refresh.clone(),
        );
        thread::Builder::new()
            .name("public address".into())
            .spawn(move || watch_public(&p, &out, &e, &r))
            .expect("spawn public address lookups");
        Self {
            collector: Collector::new(adapter.clone()).ok(),
            adapter,
            public,
            results,
            every,
            refresh,
        }
    }
}

/// Looks each family's Public Address up on start, every member interval, and soon after
/// `refresh` is set (spec `rules/public-address.md`, Refresh). A lookup that reads an address
/// is a success; one that reads none is a failure.
fn watch_public(
    out: &Public,
    results: &Mutex<Vec<model::ProbeResult>>,
    every: &Mutex<[Option<Duration>; 2]>,
    refresh: &AtomicBool,
) {
    let d = config::defaults::get().public_address;
    let t = Duration::from_secs(5);
    let mut due = [std::time::Instant::now(); 2];
    // A refresh asked for while the path is down, as it often is just after a Link change,
    // waits for the path rather than being dropped.
    let mut pending = [false; 2];
    loop {
        let now = std::time::Instant::now();
        if refresh.swap(false, Ordering::Relaxed) {
            pending = [true; 2];
        }
        let every = *every.lock().unwrap();
        for (i, v6) in [false, true].into_iter().enumerate() {
            let Some(e) = every[i] else { continue };
            if !(pending[i] || now >= due[i]) || !probe::path_up() {
                continue;
            }
            pending[i] = false;
            due[i] = now + e;
            let url = if v6 {
                &d.https_url_ipv6
            } else {
                &d.https_url_ipv4
            };
            let start = std::time::Instant::now();
            let reading = probe::public::lookup(&d.dns_server, &d.dns_name, url, v6, t);
            let ok = reading != probe::public::Reading::None;
            results.lock().unwrap().push(model::ProbeResult {
                probe: format!("public://{}", if v6 { "ip6" } else { "ip4" })
                    .parse()
                    .expect("a public URL"),
                at: model::now(),
                rtt_ms: ok.then(|| probe::rtt_ms(start.elapsed())),
            });
            let mut o = out.lock().unwrap();
            let both =
                o.get_or_insert([probe::public::Reading::None, probe::public::Reading::None]);
            both[i] = reading;
        }
        thread::sleep(Duration::from_secs(1));
    }
}

impl Sensors for SystemSensors {
    fn sample(&mut self) -> Option<Sample> {
        // Counters can fail to open early in a session; keep trying each Sample.
        if self.collector.is_none() {
            self.collector = Collector::new(self.adapter.clone()).ok();
            return None;
        }
        self.collector.as_mut().map(Collector::sample)
    }

    fn processes(&mut self, limit: usize) -> Vec<ProcessRow> {
        self.collector
            .as_mut()
            .map(|c| c.processes(limit))
            .unwrap_or_default()
    }

    fn adapters(&mut self) -> Vec<String> {
        self.collector
            .as_ref()
            .map(|c| c.adapters().into_iter().map(|a| a.alias).collect())
            .unwrap_or_default()
    }

    fn set_adapter(&mut self, a: AdapterChoice) {
        if let Some(c) = &mut self.collector {
            c.set_adapter(a.clone());
        }
        self.adapter = a;
    }

    fn slept_s(&mut self) -> f64 {
        collect::slept_s()
    }

    fn links(&mut self) -> Vec<model::Link> {
        probe::links()
    }

    fn public_address(&mut self) -> Option<[probe::public::Reading; 2]> {
        self.public.lock().unwrap().clone()
    }

    fn refresh_public(&mut self) {
        self.refresh.store(true, Ordering::Relaxed);
    }

    fn set_public_every(&mut self, every: [Option<Duration>; 2]) {
        *self.every.lock().unwrap() = every;
    }

    fn public_results(&mut self) -> Vec<model::ProbeResult> {
        std::mem::take(&mut *self.results.lock().unwrap())
    }

    fn set_links(&mut self, luids: Vec<u64>) {
        if let Some(c) = &mut self.collector {
            c.set_links(luids);
        }
    }

    fn network(&mut self) -> Network {
        Network {
            path_up: probe::path_up(),
            captive_portal: probe::captive::os_says_captive(),
            ..Network::default()
        }
    }
}
