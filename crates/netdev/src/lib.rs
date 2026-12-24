//! Linux's network interfaces and routes, asked of the kernel over rtnetlink without root.
//! Empty on every other platform.
#![cfg(target_os = "linux")]

mod netlink;

use std::{
    ffi::CStr,
    fs,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    path::Path,
};

pub use netlink::{Route, neighbor, route};

/// What the default route is looked up for, as on Windows.
pub const INTERNET_V4: IpAddr = IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1));
pub const INTERNET_V6: IpAddr =
    IpAddr::V6(Ipv6Addr::new(0x2606, 0x4700, 0x4700, 0, 0, 0, 0, 0x1111));

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Ethernet,
    WiFi,
    Vpn,
    Cellular,
    Other,
}

/// An interface that is up, other than loopback.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Interface {
    pub name: String,
    pub index: u32,
    pub kind: Kind,
    pub addrs: Vec<IpAddr>,
}

/// A number for an interface that survives a restart, which its index does not: FNV-1a of its
/// name. History keys a Link by it, as it does by the NET_LUID on Windows.
pub fn id(name: &str) -> u64 {
    name.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// https://man7.org/linux/man-pages/man3/getifaddrs.3.html
pub fn interfaces() -> Vec<Interface> {
    let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
    if unsafe { libc::getifaddrs(&mut list) } != 0 {
        return Vec::new();
    }
    let mut out: Vec<Interface> = Vec::new();
    let mut next = list;
    while let Some(a) = unsafe { next.as_ref() } {
        next = a.ifa_next;
        let up = (libc::IFF_UP | libc::IFF_RUNNING) as u32;
        if a.ifa_flags & up != up || a.ifa_flags & libc::IFF_LOOPBACK as u32 != 0 {
            continue;
        }
        let c = unsafe { CStr::from_ptr(a.ifa_name) };
        let name = c.to_string_lossy().into_owned();
        let i = out.iter().position(|i| i.name == name).unwrap_or_else(|| {
            out.push(Interface {
                index: unsafe { libc::if_nametoindex(a.ifa_name) },
                kind: kind(&Path::new("/sys/class/net").join(&name)),
                name,
                addrs: Vec::new(),
            });
            out.len() - 1
        });
        out[i].addrs.extend(unsafe { ip(a.ifa_addr) });
    }
    unsafe { libc::freeifaddrs(list) };
    out.retain(|i| i.index != 0);
    out
}

/// The interface with this index, up or not.
pub fn name(index: u32) -> Option<String> {
    let mut buf = [0 as libc::c_char; libc::IF_NAMESIZE];
    let p = unsafe { libc::if_indextoname(index, buf.as_mut_ptr()) };
    (!p.is_null()).then(|| unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned())
}

/// The interface that carries the default route, IPv4's before IPv6's.
pub fn default_interface() -> Option<u32> {
    [INTERNET_V4, INTERNET_V6]
        .into_iter()
        .find_map(|to| route(to, None))
        .map(|r| r.index)
}

/// # Safety
/// `sa` is null or a socket address of the size its family has.
unsafe fn ip(sa: *const libc::sockaddr) -> Option<IpAddr> {
    match i32::from(unsafe { sa.as_ref() }?.sa_family) {
        libc::AF_INET => {
            let a = unsafe { sa.cast::<libc::sockaddr_in>().read_unaligned() };
            Some(Ipv4Addr::from(a.sin_addr.s_addr.to_ne_bytes()).into())
        }
        libc::AF_INET6 => {
            let a = unsafe { sa.cast::<libc::sockaddr_in6>().read_unaligned() };
            Some(Ipv6Addr::from(a.sin6_addr.s6_addr).into())
        }
        _ => None,
    }
}

/// From the interface's directory in sysfs.
/// https://www.kernel.org/doc/Documentation/ABI/testing/sysfs-class-net
fn kind(dir: &Path) -> Kind {
    let read = |f: &str| fs::read_to_string(dir.join(f)).unwrap_or_default();
    let uevent = read("uevent");
    let devtype = uevent.lines().find_map(|l| l.strip_prefix("DEVTYPE="));
    if dir.join("tun_flags").exists() || devtype == Some("wireguard") {
        return Kind::Vpn;
    }
    if devtype == Some("wlan") || dir.join("phy80211").exists() || dir.join("wireless").exists() {
        return Kind::WiFi;
    }
    if devtype == Some("wwan") {
        return Kind::Cellular;
    }
    // ARPHRD_ETHER, from linux/if_arp.h.
    match read("type").trim() {
        "1" => Kind::Ethernet,
        _ => Kind::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_follows_the_name() {
        assert_eq!(id("eth0"), id("eth0"));
        assert_ne!(id("eth0"), id("eth1"));
    }

    #[test]
    fn interfaces_are_classed_by_sysfs() {
        let root = std::env::temp_dir().join(format!("netdev-{}", std::process::id()));
        let make = |name: &str, files: &[(&str, &str)]| {
            let dir = root.join(name);
            fs::create_dir_all(&dir).unwrap();
            for (f, text) in files {
                fs::write(dir.join(f), text).unwrap();
            }
            kind(&dir)
        };
        assert_eq!(make("eth0", &[("type", "1\n")]), Kind::Ethernet);
        assert_eq!(
            make("wlan0", &[("type", "1\n"), ("uevent", "DEVTYPE=wlan\n")]),
            Kind::WiFi
        );
        assert_eq!(
            make(
                "wg0",
                &[("type", "65534\n"), ("uevent", "DEVTYPE=wireguard\n")]
            ),
            Kind::Vpn
        );
        assert_eq!(
            make("tun0", &[("type", "65534\n"), ("tun_flags", "0x1002\n")]),
            Kind::Vpn
        );
        assert_eq!(
            make("wwan0", &[("type", "1\n"), ("uevent", "DEVTYPE=wwan\n")]),
            Kind::Cellular
        );
        assert_eq!(make("ppp0", &[("type", "512\n")]), Kind::Other);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn loopback_routes_to_itself() {
        let r = route("127.0.0.1".parse().unwrap(), None).unwrap();
        assert_eq!(name(r.index).as_deref(), Some("lo"));
        assert_eq!(r.gateway, None);
    }
}
