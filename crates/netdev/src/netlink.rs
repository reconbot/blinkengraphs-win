//! One question, one answer: `RTM_GETROUTE` and `RTM_GETNEIGH` over a netlink socket.
//! https://man7.org/linux/man-pages/man7/rtnetlink.7.html

use std::{
    mem::{size_of, zeroed},
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
};

/// How the kernel would send to an address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Route {
    /// The interface it leaves from.
    pub index: u32,
    /// The router it goes to, or `None` where the address is on the interface's own network.
    pub gateway: Option<IpAddr>,
}

// linux/rtnetlink.h and linux/neighbour.h, as wire formats.
const RTA_DST: u16 = 1;
const RTA_OIF: u16 = 4;
const RTA_GATEWAY: u16 = 5;
const RTA_MULTIPATH: u16 = 9;
const RTA_VIA: u16 = 18;
const NDA_DST: u16 = 1;
const NDA_LLADDR: u16 = 2;
/// Answer with the route table's own entry. Without it, asking about an interface that has no
/// route gets an invented on-link one, since IPv4 then assumes the address is on its network.
const RTM_F_FIB_MATCH: u32 = 0x2000;
const RTN_UNICAST: u8 = 1;
const RTN_LOCAL: u8 = 2;
const HEADER: usize = size_of::<libc::nlmsghdr>();
const ROUTE_BODY: usize = 12;
const NEIGHBOR_BODY: usize = 12;

/// The route to `to`, policy rules included, through interface `via` or whichever is best.
pub fn route(to: IpAddr, via: Option<u32>) -> Option<Route> {
    let mut body = vec![family(to), bits(to), 0, 0, 0, 0, 0, 0];
    body.extend(RTM_F_FIB_MATCH.to_ne_bytes());
    attr(&mut body, RTA_DST, &octets(to));
    if let Some(i) = via {
        attr(&mut body, RTA_OIF, &i.to_ne_bytes());
    }
    let reply = ask(libc::RTM_GETROUTE, libc::RTM_NEWROUTE, &body)?;
    parse_route(&reply, via)
}

fn parse_route(reply: &[u8], via: Option<u32>) -> Option<Route> {
    let kind = *reply.get(7)?;
    if kind != RTN_UNICAST && kind != RTN_LOCAL {
        return None;
    }
    let (mut index, mut gateway) = (None, None);
    for (k, v) in attrs(reply.get(ROUTE_BODY..)?) {
        match k {
            RTA_OIF => index = u32_at(v, 0),
            RTA_GATEWAY | RTA_VIA => gateway = hop(k, v),
            RTA_MULTIPATH => {
                // Several equal routes: the one through `via`, else the first.
                let hops = next_hops(v);
                let (i, g) = hops
                    .iter()
                    .find(|(i, _)| Some(*i) == via)
                    .or_else(|| hops.first())?;
                (index, gateway) = (Some(*i), *g);
            }
            _ => {}
        }
    }
    let index = index?;
    via.is_none_or(|v| v == index)
        .then_some(Route { index, gateway })
}

/// `struct rtnexthop`s: length, flags, hops and interface, then attributes of their own.
fn next_hops(mut b: &[u8]) -> Vec<(u32, Option<IpAddr>)> {
    let mut out = Vec::new();
    while let (Some(len), Some(index)) = (u16_at(b, 0), u32_at(b, 4)) {
        let len = usize::from(len);
        let Some(own) = b.get(8..len) else { break };
        out.push((index, attrs(own).find_map(|(k, v)| hop(k, v))));
        b = b.get(align(len)..).unwrap_or_default();
    }
    out
}

fn hop(kind: u16, v: &[u8]) -> Option<IpAddr> {
    match kind {
        RTA_GATEWAY => addr(v),
        // An IPv4 route through an IPv6 router: its family, then its address.
        RTA_VIA => addr(v.get(2..)?),
        _ => None,
    }
}

/// The MAC address of `addr` on interface `index`, when the kernel has resolved it.
pub fn neighbor(index: u32, addr: IpAddr) -> Option<[u8; 6]> {
    let mut body = vec![family(addr), 0, 0, 0];
    body.extend(index.to_ne_bytes());
    body.extend([0; NEIGHBOR_BODY - 8]);
    attr(&mut body, NDA_DST, &octets(addr));
    let reply = ask(libc::RTM_GETNEIGH, libc::RTM_NEWNEIGH, &body)?;
    attrs(reply.get(NEIGHBOR_BODY..)?)
        .find(|(k, _)| *k == NDA_LLADDR)
        .and_then(|(_, v)| v.try_into().ok())
        .filter(|m| *m != [0; 6])
}

/// The body of the kernel's one reply of type `want`, or `None` when it answers with an error.
fn ask(kind: u16, want: u16, body: &[u8]) -> Option<Vec<u8>> {
    let fd = unsafe {
        libc::socket(
            libc::AF_NETLINK,
            libc::SOCK_RAW | libc::SOCK_CLOEXEC,
            libc::NETLINK_ROUTE,
        )
    };
    if fd < 0 {
        return None;
    }
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    // The kernel answers before send returns; the timeout only bounds a broken one.
    let timeout = libc::timeval {
        tv_sec: 1,
        ..unsafe { zeroed() }
    };
    unsafe {
        libc::setsockopt(
            fd.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_RCVTIMEO,
            (&raw const timeout).cast(),
            size_of::<libc::timeval>() as u32,
        )
    };
    let mut msg = Vec::with_capacity(HEADER + body.len());
    msg.extend(((HEADER + body.len()) as u32).to_ne_bytes());
    msg.extend(kind.to_ne_bytes());
    msg.extend((libc::NLM_F_REQUEST as u16).to_ne_bytes());
    msg.extend(1u32.to_ne_bytes()); // Sequence.
    msg.extend(0u32.to_ne_bytes()); // Port: the kernel fills it in.
    msg.extend(body);
    // An unconnected netlink socket sends to the kernel.
    let sent = unsafe { libc::send(fd.as_raw_fd(), msg.as_ptr().cast(), msg.len(), 0) };
    if sent != msg.len() as isize {
        return None;
    }
    let mut buf = vec![0u8; 16 * 1024];
    let n = unsafe { libc::recv(fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len(), 0) };
    let reply = buf.get(..usize::try_from(n).ok()?)?;
    let len = u32_at(reply, 0)? as usize;
    (u16_at(reply, 4)? == want).then(|| reply.get(HEADER..len).map(<[u8]>::to_vec))?
}

fn align(n: usize) -> usize {
    n.next_multiple_of(4)
}

fn attr(out: &mut Vec<u8>, kind: u16, v: &[u8]) {
    out.extend(((4 + v.len()) as u16).to_ne_bytes());
    out.extend(kind.to_ne_bytes());
    out.extend(v);
    out.resize(align(out.len()), 0);
}

fn attrs(mut b: &[u8]) -> impl Iterator<Item = (u16, &[u8])> {
    std::iter::from_fn(move || {
        let len = usize::from(u16_at(b, 0)?);
        // The top two bits are flags.
        let kind = u16_at(b, 2)? & 0x3fff;
        let v = b.get(4..len)?;
        b = b.get(align(len)..).unwrap_or_default();
        Some((kind, v))
    })
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_ne_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_ne_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn family(a: IpAddr) -> u8 {
    (if a.is_ipv4() {
        libc::AF_INET
    } else {
        libc::AF_INET6
    }) as u8
}

fn bits(a: IpAddr) -> u8 {
    if a.is_ipv4() { 32 } else { 128 }
}

fn octets(a: IpAddr) -> Vec<u8> {
    match a {
        IpAddr::V4(a) => a.octets().to_vec(),
        IpAddr::V6(a) => a.octets().to_vec(),
    }
}

fn addr(b: &[u8]) -> Option<IpAddr> {
    if let Ok(v4) = <[u8; 4]>::try_from(b) {
        return Some(Ipv4Addr::from(v4).into());
    }
    Some(Ipv6Addr::from(<[u8; 16]>::try_from(b).ok()?).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(kind: u8, attributes: &[(u16, Vec<u8>)]) -> Vec<u8> {
        let mut b = vec![0u8; ROUTE_BODY];
        b[7] = kind;
        for (k, v) in attributes {
            attr(&mut b, *k, v);
        }
        b
    }

    #[test]
    fn a_route_names_its_interface_and_router() {
        let b = reply(
            RTN_UNICAST,
            &[
                (RTA_GATEWAY, vec![192, 0, 2, 1]),
                (RTA_OIF, 3u32.to_ne_bytes().to_vec()),
            ],
        );
        let want = Route {
            index: 3,
            gateway: Some("192.0.2.1".parse().unwrap()),
        };
        assert_eq!(parse_route(&b, None), Some(want));
        assert_eq!(parse_route(&b, Some(3)), Some(want));
        assert_eq!(parse_route(&b, Some(4)), None, "another interface's route");
    }

    #[test]
    fn an_unreachable_route_is_none() {
        let b = reply(7, &[(RTA_OIF, 1u32.to_ne_bytes().to_vec())]);
        assert_eq!(parse_route(&b, None), None);
    }

    #[test]
    fn of_several_equal_routes_the_asked_interface_wins() {
        let mut hops = Vec::new();
        for (index, last) in [(2u32, 1u8), (5, 9)] {
            hops.extend(16u16.to_ne_bytes());
            hops.extend([0, 0]);
            hops.extend(index.to_ne_bytes());
            attr(&mut hops, RTA_GATEWAY, &[192, 0, 2, last]);
        }
        let b = reply(RTN_UNICAST, &[(RTA_MULTIPATH, hops)]);
        assert_eq!(parse_route(&b, None).unwrap().index, 2);
        assert_eq!(
            parse_route(&b, Some(5)).unwrap().gateway,
            Some("192.0.2.9".parse().unwrap())
        );
    }

    #[test]
    fn a_short_reply_is_no_route() {
        assert_eq!(parse_route(&[], None), None);
        assert_eq!(parse_route(&[0; 7], None), None);
        assert_eq!(attrs(&[0; 8]).count(), 0);
    }
}
