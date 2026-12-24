//! Reverse DNS for Hop addresses, like mtr (spec `rules/hop-trace.md`, "Names").

use std::{
    collections::HashMap,
    net::IpAddr,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    thread,
};

enum Entry {
    Pending,
    Done(Option<String>),
}

fn cache() -> &'static Mutex<HashMap<IpAddr, Entry>> {
    static CACHE: OnceLock<Mutex<HashMap<IpAddr, Entry>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// Bumped by [`forget`], so a lookup started on the old network can't refill the cache.
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// Drops every cached name, for when the network changes and a resolver may answer differently.
pub fn forget() {
    let mut c = cache().lock().unwrap();
    GENERATION.fetch_add(1, Ordering::SeqCst);
    c.clear();
}

/// The PTR name for `addr`, cached for the session. The first call starts a background lookup
/// and returns `None`, as does an address without a name; a lookup never blocks the caller.
pub fn name(addr: IpAddr) -> Option<String> {
    let mut c = cache().lock().unwrap();
    match c.get(&addr) {
        Some(Entry::Done(n)) => return n.clone(),
        Some(Entry::Pending) => return None,
        None => {}
    }
    c.insert(addr, Entry::Pending);
    let generation = GENERATION.load(Ordering::SeqCst);
    drop(c);
    thread::spawn(move || {
        let n = lookup(addr);
        let mut c = cache().lock().unwrap();
        if GENERATION.load(Ordering::SeqCst) == generation {
            c.insert(addr, Entry::Done(n));
        }
    });
    None
}

#[cfg(windows)]
fn lookup(addr: IpAddr) -> Option<String> {
    crate::win::reverse_dns(addr)
}

#[cfg(target_os = "linux")]
fn lookup(addr: IpAddr) -> Option<String> {
    crate::linux::reverse_dns(addr)
}

#[cfg(not(any(windows, target_os = "linux")))]
fn lookup(_: IpAddr) -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The cache is global, and `forget` would clear it under the other test.
    static SERIAL: Mutex<()> = Mutex::new(());

    #[test]
    fn first_call_never_blocks_and_repeats_are_cached() {
        let _serial = SERIAL.lock().unwrap();
        let a: IpAddr = "192.0.2.1".parse().unwrap();
        assert_eq!(name(a), None);
        assert!(cache().lock().unwrap().contains_key(&a));
    }

    #[test]
    fn forgetting_drops_names_and_lookups_already_running() {
        let _serial = SERIAL.lock().unwrap();
        let a: IpAddr = "192.0.2.2".parse().unwrap();
        cache()
            .lock()
            .unwrap()
            .insert(a, Entry::Done(Some("old.example".into())));
        forget();
        assert!(!cache().lock().unwrap().contains_key(&a));
    }
}
