//! Every Metric from /proc, which any user may read (ADR 0053).
//! https://man7.org/linux/man-pages/man5/proc.5.html

use crate::calc::{LinkTracker, NetCounters, NetTracker, counter_delta, per_sec, share_pct};
use crate::{AdapterChoice, AdapterInfo};
use model::{Disk, Metric, ProcessRow, Sample};
use std::{fs, io, path::Path, time::Instant};

pub struct Collector {
    adapter: AdapterChoice,
    last: Counters,
    last_sample: Instant,
    net: NetTracker,
    /// The Links' interfaces, by `netdev::id`.
    links: Vec<u64>,
    link_rates: LinkTracker,
}

/// Everything that only means something as a difference from the last Sample.
#[derive(Clone, Debug, Default, PartialEq)]
struct Counters {
    /// The whole machine, then each logical CPU.
    cpu: Vec<Cpu>,
    pages_in: u64,
    disks: Vec<(String, DiskCounters)>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Cpu {
    busy: u64,
    all: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct DiskCounters {
    requests: u64,
    /// Summed over requests, so it runs faster than the clock when they overlap.
    request_ms: u64,
    read_bytes: u64,
    written_bytes: u64,
    /// With at least one request in flight.
    busy_ms: u64,
    in_flight: u64,
}

impl Collector {
    pub fn new(adapter: AdapterChoice) -> io::Result<Self> {
        // Without it nothing here works, as in a sandbox with no /proc.
        fs::metadata("/proc/stat")?;
        let mut c = Self {
            adapter,
            last: Counters::default(),
            last_sample: Instant::now(),
            net: NetTracker::default(),
            links: Vec::new(),
            link_rates: LinkTracker::default(),
        };
        // Rates need a previous Sample, so the caller's first has one.
        c.sample();
        Ok(c)
    }

    pub fn set_adapter(&mut self, adapter: AdapterChoice) {
        self.adapter = adapter;
        self.net.reset();
    }

    pub fn adapters(&self) -> Vec<AdapterInfo> {
        let default = netdev::default_interface();
        netdev::interfaces()
            .into_iter()
            .map(|i| AdapterInfo {
                carries_default_route: default == Some(i.index),
                description: String::new(),
                alias: i.name,
            })
            .collect()
    }

    pub fn set_links(&mut self, luids: Vec<u64>) {
        self.links = luids;
    }

    pub fn sample(&mut self) -> Sample {
        let now = Instant::now();
        let secs = now.duration_since(self.last_sample).as_secs_f64();
        self.last_sample = now;
        let mut s = Sample {
            at: model::now(),
            ..Sample::default()
        };
        let counters = counters();
        rates(&self.last, &counters, secs, &mut s);
        self.last = counters;
        memory(&read("/proc/meminfo"), &mut s);

        let interfaces = net_dev(&read("/proc/net/dev"));
        let followed = match &self.adapter {
            AdapterChoice::FollowDefaultRoute => netdev::default_interface().and_then(netdev::name),
            AdapterChoice::Pinned(name) => Some(name.clone()),
        };
        let followed = followed
            .map(|name| netdev::id(&name))
            .and_then(|id| interfaces.iter().find(|(i, _)| *i == id).copied());
        let net = self.net.update(followed, secs);
        s.set(Metric::NetDown, net.down);
        s.set(Metric::NetUp, net.up);
        s.set(Metric::NetErrors, net.errors);
        let links = interfaces
            .into_iter()
            .filter(|(id, _)| self.links.contains(id))
            .collect();
        s.link_rates = self.link_rates.update(links, secs);
        s
    }

    /// Nothing on Linux shows processes yet.
    pub fn processes(&mut self, _limit: usize) -> Vec<ProcessRow> {
        Vec::new()
    }
}

/// Seconds asleep since boot: the boot clock counts sleep and the monotonic one doesn't.
/// https://man7.org/linux/man-pages/man2/clock_gettime.2.html
pub fn slept_s() -> f64 {
    let read = |clock| {
        let mut t: libc::timespec = unsafe { std::mem::zeroed() };
        unsafe { libc::clock_gettime(clock, &mut t) };
        t.tv_sec as f64 + t.tv_nsec as f64 / 1e9
    };
    let awake = read(libc::CLOCK_MONOTONIC);
    (read(libc::CLOCK_BOOTTIME) - awake).max(0.0)
}

fn read(path: &str) -> String {
    fs::read_to_string(path).unwrap_or_default()
}

fn counters() -> Counters {
    Counters {
        cpu: cpus(&read("/proc/stat")),
        pages_in: pages_in(&read("/proc/vmstat")),
        // Only a disk with hardware behind it: a loop, dm or md device repeats its disks' work.
        disks: diskstats(&read("/proc/diskstats"), |name| {
            Path::new("/sys/block").join(name).join("device").exists()
        }),
    }
}

/// `cpu` lines: user, nice, system, idle, iowait, irq, softirq, steal, and guest time already
/// counted in user. A CPU waiting for a disk is idle.
fn cpus(stat: &str) -> Vec<Cpu> {
    stat.lines()
        .take_while(|l| l.starts_with("cpu"))
        .map(|l| {
            let t: Vec<u64> = numbers(l.split_whitespace().skip(1).take(8));
            let all = t.iter().sum();
            let idle: u64 = t.iter().skip(3).take(2).sum();
            Cpu {
                busy: all - idle,
                all,
            }
        })
        .collect()
}

/// Pages read back to serve a fault. Linux counts pages swapped in, and faults that waited for
/// a disk whether or not from swap; the larger counts none twice. `pgpgin` won't do: it counts
/// every file read, so copying a file would look like paging.
fn pages_in(vmstat: &str) -> u64 {
    let get = |key: &str| field(vmstat, key).unwrap_or(0);
    get("pswpin").max(get("pgmajfault"))
}

/// https://www.kernel.org/doc/Documentation/admin-guide/iostats.rst
fn diskstats(text: &str, physical: impl Fn(&str) -> bool) -> Vec<(String, DiskCounters)> {
    text.lines()
        .filter_map(|l| {
            let mut words = l.split_whitespace().skip(2);
            let name = words.next()?;
            let n = numbers(words);
            if n.len() < 10 || !physical(name) {
                return None;
            }
            // A sector here is 512 bytes, whatever the disk's own size.
            Some((
                name.to_string(),
                DiskCounters {
                    requests: n[0] + n[4],
                    request_ms: n[3] + n[7],
                    read_bytes: n[2] * 512,
                    written_bytes: n[6] * 512,
                    in_flight: n[8],
                    busy_ms: n[9],
                },
            ))
        })
        .collect()
}

/// Each interface's counters by `netdev::id`.
fn net_dev(text: &str) -> Vec<(u64, NetCounters)> {
    text.lines()
        .filter_map(|l| {
            let (name, rest) = l.split_once(':')?;
            let n = numbers(rest.split_whitespace());
            (n.len() >= 12).then(|| {
                let c = NetCounters {
                    rx: n[0],
                    tx: n[8],
                    errors: n[2] + n[3] + n[10] + n[11],
                };
                (netdev::id(name.trim()), c)
            })
        })
        .collect()
}

/// `MemPhysical` is the RAM programs can't have. `MemCommit` counts swap with it, against both:
/// what is left before the kernel kills something. Linux's own commit charge says nothing of
/// that, since by default it promises more memory than its limit.
/// https://www.kernel.org/doc/Documentation/vm/overcommit-accounting
fn memory(meminfo: &str, s: &mut Sample) {
    let get = |key: &str| field(meminfo, key).unwrap_or(0);
    let (ram, swap) = (get("MemTotal:"), get("SwapTotal:"));
    let ram_used = ram.saturating_sub(get("MemAvailable:"));
    let swap_used = swap.saturating_sub(get("SwapFree:"));
    s.set(Metric::MemPhysical, share_pct(ram_used, ram).into());
    s.set(
        Metric::MemCommit,
        share_pct(ram_used + swap_used, ram + swap).into(),
    );
}

/// The rates between two readings `secs` apart; all zero from the first.
fn rates(was: &Counters, now: &Counters, secs: f64, s: &mut Sample) {
    if was.cpu.is_empty() {
        return;
    }
    let mut busy = was.cpu.iter().zip(&now.cpu).map(|(was, now)| {
        // Idle time can step back a little, so the parts are compared apart.
        let part = counter_delta(was.busy, now.busy);
        share_pct(part, counter_delta(was.all, now.all))
    });
    s.set(Metric::CpuBusy, busy.next().unwrap_or(0.0).into());
    s.per_core = busy.collect();

    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as f64;
    let pages = counter_delta(was.pages_in, now.pages_in);
    s.set(Metric::MemPageIns, per_sec(pages, secs) * page);

    let mut total = DiskCounters::default();
    for (name, d) in &now.disks {
        let Some((_, was)) = was.disks.iter().find(|(n, _)| n == name) else {
            continue;
        };
        let d = DiskCounters {
            requests: counter_delta(was.requests, d.requests),
            request_ms: counter_delta(was.request_ms, d.request_ms),
            read_bytes: counter_delta(was.read_bytes, d.read_bytes),
            written_bytes: counter_delta(was.written_bytes, d.written_bytes),
            busy_ms: counter_delta(was.busy_ms, d.busy_ms),
            in_flight: d.in_flight,
        };
        s.disks.push(Disk {
            busy: per_sec(d.busy_ms, secs).min(1000.0) / 10.0,
            response_ms: response_ms(&d),
        });
        total.requests += d.requests;
        total.request_ms += d.request_ms;
        total.read_bytes += d.read_bytes;
        total.written_bytes += d.written_bytes;
        total.in_flight += d.in_flight;
    }
    // The busiest disk: an average over idle ones would hide it.
    let busiest = s.disks.iter().map(|d| d.busy).fold(0.0, f64::max);
    s.set(Metric::DiskBusy, busiest);
    s.set(Metric::DiskRead, per_sec(total.read_bytes, secs));
    s.set(Metric::DiskWrite, per_sec(total.written_bytes, secs));
    s.set(Metric::DiskResponse, response_ms(&total));
    s.set(Metric::DiskQueue, total.in_flight as f64);
}

fn response_ms(d: &DiskCounters) -> f64 {
    if d.requests == 0 {
        return 0.0;
    }
    d.request_ms as f64 / d.requests as f64
}

fn numbers<'a>(words: impl Iterator<Item = &'a str>) -> Vec<u64> {
    words.map(|w| w.parse().unwrap_or(0)).collect()
}

/// The number after `key` on its own line, as /proc/meminfo and /proc/vmstat are laid out.
fn field(text: &str, key: &str) -> Option<u64> {
    text.lines().find_map(|l| {
        let mut words = l.split_whitespace();
        (words.next() == Some(key)).then(|| words.next()?.parse().ok())?
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_busy_leaves_out_idle_and_waiting_for_a_disk() {
        let was = cpus("cpu 0 0 0 0 0 0 0 0 0 0\ncpu0 0 0 0 0 0 0 0 0 0 0\nintr 5\n");
        // Guest time, the ninth, is in user already.
        let now = cpus("cpu 20 5 10 50 10 1 2 2 20 0\ncpu0 100 0 0 0 0 0 0 0 0 0\nintr 9\n");
        assert_eq!(now.len(), 2);
        let mut s = Sample::default();
        let of = |cpu| Counters {
            cpu,
            ..Counters::default()
        };
        rates(&of(was), &of(now), 1.0, &mut s);
        assert_eq!(s.get(Metric::CpuBusy), 40.0);
        assert_eq!(s.per_core, [100.0]);
    }

    #[test]
    fn memory_counts_swap_toward_what_is_left() {
        let mut s = Sample::default();
        memory(
            "MemTotal: 8000 kB\nMemFree: 100 kB\nMemAvailable: 2000 kB\nSwapTotal: 2000 kB\nSwapFree: 1000 kB\n",
            &mut s,
        );
        assert_eq!(s.get(Metric::MemPhysical), 75.0);
        assert_eq!(s.get(Metric::MemCommit), 70.0);
        memory("MemTotal: 8000 kB\nMemAvailable: 400 kB\n", &mut s);
        assert_eq!(s.get(Metric::MemCommit), 95.0, "no swap");
    }

    #[test]
    fn paging_counts_a_swapped_in_page_once() {
        assert_eq!(pages_in("pgpgin 90000\npswpin 50\npgmajfault 70\n"), 70);
        assert_eq!(pages_in("pswpin 80\npgmajfault 10\n"), 80);
    }

    #[test]
    fn disks_report_busy_share_response_and_rates() {
        let physical = |n: &str| n != "dm-0";
        let was =
            "8 0 sda 100 0 1000 200 50 0 500 100 0 1000 300\n253 0 dm-0 1 0 1 1 1 0 1 1 0 1 1\n";
        let now =
            "8 0 sda 110 0 3000 700 60 0 1500 200 3 1950 900\n253 0 dm-0 9 0 9 9 9 0 9 9 0 9 9\n";
        let of = |text| Counters {
            cpu: vec![Cpu::default()],
            disks: diskstats(text, physical),
            ..Counters::default()
        };
        let mut s = Sample::default();
        rates(&of(was), &of(now), 1.0, &mut s);
        assert_eq!(s.disks.len(), 1);
        assert_eq!(s.disks[0].busy, 95.0);
        assert_eq!(s.disks[0].response_ms, 30.0);
        assert_eq!(s.get(Metric::DiskRead), 2000.0 * 512.0);
        assert_eq!(s.get(Metric::DiskWrite), 1000.0 * 512.0);
        assert_eq!(s.get(Metric::DiskQueue), 3.0);
    }

    #[test]
    fn interfaces_count_drops_as_errors() {
        let text =
            "Inter-|   Receive\n face |bytes\n  eth0: 1000 10 1 2 0 0 0 0 500 5 3 4 0 0 0 0\n";
        let want = NetCounters {
            rx: 1000,
            tx: 500,
            errors: 10,
        };
        assert_eq!(net_dev(text), [(netdev::id("eth0"), want)]);
    }

    #[test]
    fn this_machine_gives_a_plausible_sample() {
        let mut c = Collector::new(AdapterChoice::FollowDefaultRoute).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(200));
        let s = c.sample();
        for m in [Metric::CpuBusy, Metric::MemPhysical, Metric::MemCommit] {
            assert!((0.0..=100.0).contains(&s.get(m)), "{m:?} {}", s.get(m));
        }
        assert!(s.get(Metric::MemPhysical) > 0.0);
        assert!(!s.per_core.is_empty());
        assert!(slept_s() >= 0.0);
    }
}
