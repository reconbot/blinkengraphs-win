use model::{Family, Target};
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
    cache: Mutex<HashMap<(Target, Family), Answer>>,
}

impl Resolver {
    /// Calls `changed` when the answer differs from the cached one, including the first answer.
    pub fn resolve(
        &self,
        target: &Target,
        family: Family,
        lookup: impl FnOnce(&Target) -> Option<IpAddr>,
        changed: impl FnOnce(Option<IpAddr>),
    ) -> Option<IpAddr> {
        if let Target::Addr(a) = target {
            return Some(*a);
        }
        let key = (target.clone(), family);
        if let Some(&(addr @ Some(_), Some(at))) = self.cache.lock().unwrap().get(&key)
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
            .insert(key, (addr, Some(Instant::now())));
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

/// `auto` takes the resolver's first answer, which getaddrinfo returns in RFC 6724 order
/// (spec `rules/probe.md`, Parameters).
pub(crate) fn lookup(target: &Target, family: Family) -> Option<IpAddr> {
    match target {
        Target::Addr(a) => Some(*a),
        Target::Name(name) => (name.as_str(), 0)
            .to_socket_addrs()
            .ok()?
            .map(|s| s.ip())
            .find(|a| family == Family::Auto || Family::of(*a) == family),
        #[cfg(windows)]
        Target::Gateway => crate::win::gateway(),
        #[cfg(windows)]
        Target::SystemResolver => crate::win::system_resolver(),
        #[cfg(target_os = "linux")]
        Target::Gateway => crate::linux::gateway(),
        #[cfg(target_os = "linux")]
        Target::SystemResolver => crate::linux::system_resolver(),
        #[cfg(not(any(windows, target_os = "linux")))]
        Target::Gateway | Target::SystemResolver => None,
        Target::Item(_) => None,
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
        let first = r.resolve(
            &host,
            Family::Auto,
            |t| lookup(t, Family::Auto),
            |a| seen.push(a),
        );
        assert!(first.is_some_and(|a| a.is_loopback()));
        r.resolve(
            &host,
            Family::Auto,
            |t| lookup(t, Family::Auto),
            |a| seen.push(a),
        );
        assert_eq!(seen, vec![first]);
    }

    #[test]
    fn expiring_looks_names_up_again_and_reports_only_a_new_answer() {
        let r = Resolver::default();
        let host = Target::Name("example.test".into());
        let (a, b): (IpAddr, IpAddr) = ("192.0.2.1".parse().unwrap(), "192.0.2.2".parse().unwrap());
        let mut seen = vec![];
        r.resolve(&host, Family::Auto, |_| Some(a), |x| seen.push(x));
        r.resolve(&host, Family::Auto, |_| Some(b), |x| seen.push(x));
        assert_eq!(seen, [Some(a)], "cached until expired");
        r.expire();
        r.resolve(&host, Family::Auto, |_| Some(a), |x| seen.push(x));
        assert_eq!(seen, [Some(a)], "the same answer again is no change");
        r.expire();
        assert_eq!(
            r.resolve(&host, Family::Auto, |_| Some(b), |x| seen.push(x)),
            Some(b)
        );
        assert_eq!(seen, [Some(a), Some(b)]);
    }

    #[test]
    fn literal_addresses_need_no_lookup() {
        let r = Resolver::default();
        let a: IpAddr = "192.0.2.1".parse().unwrap();
        assert_eq!(
            r.resolve(
                &Target::Addr(a),
                Family::Auto,
                |t| lookup(t, Family::Auto),
                |_| panic!()
            ),
            Some(a)
        );
    }
}
