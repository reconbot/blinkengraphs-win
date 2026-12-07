use model::Target;
use std::{
    collections::HashMap,
    net::{IpAddr, ToSocketAddrs},
    sync::Mutex,
    time::{Duration, Instant},
};

/// Spec `CONTEXT.md`, Target: a name is resolved again every 60 s and on a followed Link change.
const REFRESH: Duration = Duration::from_secs(60);

/// A name's answer, and when it was looked up: `None` once it is due again.
type Answer = (Option<IpAddr>, Option<Instant>);

#[derive(Default)]
pub struct Resolver {
    cache: Mutex<HashMap<Target, Answer>>,
}

impl Resolver {
    /// Calls `changed` when the answer differs from the cached one, including the first answer.
    pub fn resolve(
        &self,
        target: &Target,
        lookup: impl FnOnce(&Target) -> Option<IpAddr>,
        changed: impl FnOnce(Option<IpAddr>),
    ) -> Option<IpAddr> {
        if let Target::Addr(a) = target {
            return Some(*a);
        }
        if let Some(&(addr @ Some(_), Some(at))) = self.cache.lock().unwrap().get(target)
            && at.elapsed() < REFRESH
        {
            return addr;
        }
        // Lookups can block for seconds; don't hold the lock across them.
        let addr = lookup(target);
        let prev = self
            .cache
            .lock()
            .unwrap()
            .insert(target.clone(), (addr, Some(Instant::now())));
        if prev.map(|(a, _)| a) != Some(addr) {
            changed(addr);
        }
        addr
    }

    /// Every name is looked up again at its next use, as after a change of network. The old
    /// answers stay, so only a different one is reported.
    pub fn expire(&self) {
        for v in self.cache.lock().unwrap().values_mut() {
            v.1 = None;
        }
    }
}

pub(crate) fn lookup(target: &Target) -> Option<IpAddr> {
    match target {
        Target::Addr(a) => Some(*a),
        Target::Name(name) => {
            let addrs: Vec<IpAddr> = (name.as_str(), 0)
                .to_socket_addrs()
                .ok()?
                .map(|s| s.ip())
                .collect();
            // IcmpSendEcho2 and TCP hop tracing are IPv4-only.
            addrs
                .iter()
                .find(|a| a.is_ipv4())
                .or(addrs.first())
                .copied()
        }
        #[cfg(windows)]
        Target::Gateway => crate::win::gateway(),
        #[cfg(windows)]
        Target::SystemResolver => crate::win::system_resolver(),
        #[cfg(not(windows))]
        Target::Gateway | Target::SystemResolver => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_first_answer_then_only_changes() {
        let r = Resolver::default();
        let host = Target::Name("localhost".into());
        let mut seen = vec![];
        let first = r.resolve(&host, lookup, |a| seen.push(a));
        assert!(first.is_some_and(|a| a.is_loopback()));
        r.resolve(&host, lookup, |a| seen.push(a));
        assert_eq!(seen, vec![first]);
    }

    #[test]
    fn expiring_looks_names_up_again_and_reports_only_a_new_answer() {
        let r = Resolver::default();
        let host = Target::Name("example.test".into());
        let (a, b): (IpAddr, IpAddr) = ("192.0.2.1".parse().unwrap(), "192.0.2.2".parse().unwrap());
        let mut seen = vec![];
        r.resolve(&host, |_| Some(a), |x| seen.push(x));
        r.resolve(&host, |_| Some(b), |x| seen.push(x));
        assert_eq!(seen, [Some(a)], "cached until expired");
        r.expire();
        r.resolve(&host, |_| Some(a), |x| seen.push(x));
        assert_eq!(seen, [Some(a)], "the same answer again is no change");
        r.expire();
        assert_eq!(r.resolve(&host, |_| Some(b), |x| seen.push(x)), Some(b));
        assert_eq!(seen, [Some(a), Some(b)]);
    }

    #[test]
    fn literal_addresses_need_no_lookup() {
        let r = Resolver::default();
        let a: IpAddr = "192.0.2.1".parse().unwrap();
        assert_eq!(r.resolve(&Target::Addr(a), lookup, |_| panic!()), Some(a));
    }
}
