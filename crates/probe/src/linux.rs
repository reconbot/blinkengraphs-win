//! Linux's half of the Transport, with no root and no capabilities (ADR 0053).

use crate::{
    http::Url,
    trace::Hop,
    transport::{Echo, HttpAnswer, HttpTiming, Sent},
};
use model::{Link, LinkId, LinkKind};
use rustls::{ClientConfig, ClientConnection, pki_types::ServerName};
use socket2::{Domain, Protocol, SockAddr, SockRef, Socket, Type};
use std::{
    collections::HashMap,
    ffi::CStr,
    fs,
    io::{self, ErrorKind, Read, Write},
    mem::{size_of, zeroed},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket},
    os::fd::{AsRawFd, RawFd},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

/// Every interface that is up and can reach beyond itself: it has a Gateway, or it carries a
/// default route on-link, as a VPN may.
pub fn links() -> Vec<Link> {
    let default = [netdev::INTERNET_V4, netdev::INTERNET_V6].map(|to| netdev::route(to, None));
    netdev::interfaces()
        .into_iter()
        .filter_map(|i| {
            let gateway = [netdev::INTERNET_V4, netdev::INTERNET_V6]
                .into_iter()
                .find_map(|to| netdev::route(to, Some(i.index))?.gateway)
                .filter(|_| i.kind != netdev::Kind::Cellular);
            let default_route = default.iter().flatten().any(|r| r.index == i.index);
            if gateway.is_none() && !default_route {
                return None;
            }
            Some(Link {
                id: LinkId {
                    luid: netdev::id(&i.name),
                    gateway,
                    gateway_mac: gateway.and_then(|g| gateway_mac(i.index, g)),
                },
                alias: i.name,
                kind: match i.kind {
                    netdev::Kind::Ethernet => LinkKind::Ethernet,
                    netdev::Kind::WiFi => LinkKind::WiFi,
                    netdev::Kind::Vpn => LinkKind::Vpn,
                    netdev::Kind::Cellular => LinkKind::Cellular,
                    netdev::Kind::Other => LinkKind::Other,
                },
                index_v4: i.index,
                index_v6: i.index,
                source_v4: i.addrs.iter().find_map(|a| match a {
                    IpAddr::V4(a) if !a.is_link_local() => Some(*a),
                    _ => None,
                }),
                source_v6: i.addrs.iter().find_map(|a| match a {
                    IpAddr::V6(a) if !a.is_unicast_link_local() => Some(*a),
                    _ => None,
                }),
                default_route,
            })
        })
        .collect()
}

/// The Gateway's MAC address, asking for it when the neighbor table has none. Once read it is
/// kept for the process, so an entry that ages out doesn't rename the Link (spec
/// `rules/history.md`, Links).
fn gateway_mac(index: u32, gateway: IpAddr) -> Option<[u8; 6]> {
    /// MAC by (interface index, Gateway).
    type Seen = Mutex<HashMap<(u32, IpAddr), [u8; 6]>>;
    static SEEN: OnceLock<Seen> = OnceLock::new();
    let seen = SEEN.get_or_init(Default::default);
    if let Some(mac) = seen.lock().unwrap().get(&(index, gateway)) {
        return Some(*mac);
    }
    let mac = netdev::neighbor(index, gateway).or_else(|| {
        // Any packet makes the kernel resolve it; this one goes to the discard port.
        let any: IpAddr = match gateway {
            IpAddr::V4(_) => Ipv4Addr::UNSPECIFIED.into(),
            IpAddr::V6(_) => Ipv6Addr::UNSPECIFIED.into(),
        };
        let socket = UdpSocket::bind((any, 0)).ok()?;
        bind_to(SockRef::from(&socket), Some(index)).ok()?;
        socket.send_to(&[], (gateway, 9)).ok()?;
        (0..10).find_map(|_| {
            std::thread::sleep(Duration::from_millis(10));
            netdev::neighbor(index, gateway)
        })
    })?;
    seen.lock().unwrap().insert((index, gateway), mac);
    Some(mac)
}

/// A resolver on this machine, such as dnsmasq, is on no Link but answers for the one in use.
pub(crate) fn routes(link: &Link, to: IpAddr) -> bool {
    to.is_loopback() || netdev::route(to, Some(link.index_v4)).is_some()
}

pub(crate) fn family_up(v6: bool) -> bool {
    let to = if v6 {
        netdev::INTERNET_V6
    } else {
        netdev::INTERNET_V4
    };
    netdev::route(to, None).is_some()
}

pub fn gateway() -> Option<IpAddr> {
    let r = netdev::route(netdev::INTERNET_V4, None)?;
    // A cellular Link has no Gateway, whatever next hop its route names.
    let cellular = netdev::interfaces()
        .iter()
        .any(|i| i.index == r.index && i.kind == netdev::Kind::Cellular);
    r.gateway.filter(|_| !cellular)
}

/// The first server in resolv.conf. systemd-resolved lists only its own stub there and the
/// network's servers in a file of its own, which is what `dns://system` measures.
/// https://www.freedesktop.org/software/systemd/man/latest/systemd-resolved.service.html
pub fn system_resolver() -> Option<IpAddr> {
    let first = |path: &str| nameserver(&fs::read_to_string(path).ok()?);
    let stub = |a: &IpAddr| *a == IpAddr::V4(Ipv4Addr::new(127, 0, 0, 53));
    match first("/etc/resolv.conf") {
        Some(a) if stub(&a) => first("/run/systemd/resolve/resolv.conf").or(Some(a)),
        other => other,
    }
}

fn nameserver(resolv_conf: &str) -> Option<IpAddr> {
    resolv_conf.lines().find_map(|l| {
        let mut words = l.split_whitespace();
        // A link-local server's `%eth0` zone doesn't fit an IpAddr; the next one is used.
        (words.next() == Some("nameserver")).then(|| words.next()?.parse().ok())?
    })
}

/// The PTR name for `addr`, or `None` when it has none.
/// https://man7.org/linux/man-pages/man3/getnameinfo.3.html
pub fn reverse_dns(addr: IpAddr) -> Option<String> {
    let sa = SockAddr::from(SocketAddr::new(addr, 0));
    let mut host = [0 as libc::c_char; libc::NI_MAXHOST as usize];
    let rc = unsafe {
        libc::getnameinfo(
            sa.as_ptr().cast(),
            sa.len(),
            host.as_mut_ptr(),
            host.len() as libc::socklen_t,
            std::ptr::null_mut(),
            0,
            libc::NI_NAMEREQD,
        )
    };
    (rc == 0).then(|| {
        unsafe { CStr::from_ptr(host.as_ptr()) }
            .to_string_lossy()
            .into_owned()
    })
}

/// Sends a socket's traffic out `via`'s interface.
pub(crate) fn leave_from<'s>(
    socket: impl Into<SockRef<'s>>,
    via: Option<&Link>,
    to: IpAddr,
) -> io::Result<()> {
    let index = via.filter(|_| !to.is_loopback()).map(|l| l.index_v4);
    match bind_to(socket.into(), index) {
        // Before Linux 5.7 only root may bind; the default route's Link is where it goes anyway.
        Err(e)
            if e.kind() == ErrorKind::PermissionDenied && via.is_some_and(|l| l.default_route) =>
        {
            Ok(())
        }
        r => r,
    }
}

fn bind_to(socket: SockRef<'_>, index: Option<u32>) -> io::Result<()> {
    let Some(index) = index else { return Ok(()) };
    let name = netdev::name(index).ok_or(ErrorKind::NotFound)?;
    socket.bind_device(Some(name.as_bytes()))
}

fn set<T>(fd: RawFd, level: i32, name: i32, value: T) -> bool {
    let len = size_of::<T>() as libc::socklen_t;
    unsafe { libc::setsockopt(fd, level, name, (&raw const value).cast(), len) == 0 }
}

/// Echo requests need no root where `net.ipv4.ping_group_range` includes one of the user's
/// groups, as systemd sets it for everyone. It covers IPv6 too.
/// https://man7.org/linux/man-pages/man7/icmp.7.html
fn ping_socket(v6: bool) -> io::Result<Socket> {
    let (domain, protocol) = if v6 {
        (Domain::IPV6, Protocol::ICMPV6)
    } else {
        (Domain::IPV4, Protocol::ICMPV4)
    };
    Socket::new(domain, Type::DGRAM, Some(protocol))
}

/// Whether this user may send an echo request.
pub fn may_ping() -> bool {
    ping_socket(false).is_ok()
}

const ECHO_HEADER: usize = 8;
const PAYLOAD: usize = 32;

/// Every `(destination, ttl)` echo at once, or `None` where this user may not ping. One socket
/// per IP version carries them all, told apart by sequence number; routers' answers come back
/// on its error queue.
pub fn echo(
    via: Option<&Link>,
    requests: &[(IpAddr, u8)],
    timeout: Duration,
) -> Option<Vec<Sent<Echo>>> {
    let mut out = vec![Sent::Lost; requests.len()];
    let mut sent_at = vec![None; requests.len()];
    // A late reply to an earlier batch can reach a socket that got the same id since.
    let token = std::hash::BuildHasher::hash_one(&std::hash::RandomState::new(), 0u8);
    let mut sockets = Vec::new();
    for v6 in [false, true] {
        if !requests.iter().any(|(a, _)| a.is_ipv6() == v6) {
            continue;
        }
        let socket = match ping_socket(v6) {
            Ok(s) => s,
            Err(e) if e.kind() == ErrorKind::PermissionDenied => return None,
            // No IPv6 in this kernel: nothing to send on.
            Err(_) => continue,
        };
        let fd = socket.as_raw_fd();
        let (level, errors, ttls) = if v6 {
            (libc::SOL_IPV6, libc::IPV6_RECVERR, libc::IPV6_RECVHOPLIMIT)
        } else {
            (libc::SOL_IP, libc::IP_RECVERR, libc::IP_RECVTTL)
        };
        set(fd, level, errors, 1i32);
        set(fd, level, ttls, 1i32);
        sockets.push((v6, socket));
    }
    for (v6, socket) in &sockets {
        for (i, (to, ttl)) in requests.iter().enumerate() {
            if to.is_ipv6() != *v6 {
                continue;
            }
            if leave_from(socket, via, *to).is_err() {
                continue;
            }
            let ttl_set = if *v6 {
                socket.set_unicast_hops_v6(u32::from(*ttl))
            } else {
                socket.set_ttl_v4(u32::from(*ttl))
            };
            if ttl_set.is_err() {
                continue;
            }
            let mut packet = [0u8; ECHO_HEADER + PAYLOAD];
            packet[0] = if *v6 { 128 } else { 8 };
            // The kernel fills in the id and the checksum.
            packet[6..8].copy_from_slice(&(i as u16).to_be_bytes());
            packet[8..16].copy_from_slice(&token.to_ne_bytes());
            let to = SockAddr::from(SocketAddr::new(*to, 0));
            // A router's answer to an earlier echo fails the next send once, unsent.
            let mut tries = 0;
            let result = loop {
                sent_at[i] = Some(Instant::now());
                match socket.send_to(&packet, &to) {
                    Err(e) if tries < 3 && e.kind() != ErrorKind::PermissionDenied => tries += 1,
                    r => break r,
                }
            };
            if let Err(e) = result {
                sent_at[i] = None;
                out[i] = crate::net::refused(&e);
            }
        }
    }

    let deadline = Instant::now() + timeout;
    let mut waiting = sent_at.iter().flatten().count();
    while waiting > 0 {
        let fds: Vec<RawFd> = sockets.iter().map(|(_, s)| s.as_raw_fd()).collect();
        if poll(&fds, libc::POLLIN, deadline).is_empty() {
            break;
        }
        for (v6, socket) in &sockets {
            while let Some(m) = answer(socket.as_raw_fd(), *v6, token) {
                let i = usize::from(m.sequence);
                let Some(at) = sent_at.get_mut(i).and_then(Option::take) else {
                    continue;
                };
                waiting -= 1;
                out[i] = Sent::Reply(Echo {
                    from: m.from,
                    rtt: m.at.duration_since(at),
                    reached: m.status == 0,
                    status: m.status,
                    reply_ttl: m.ttl,
                });
            }
        }
    }
    Some(out)
}

/// The descriptors with something to read, or an error queued, before `deadline`.
fn poll(fds: &[RawFd], events: i16, deadline: Instant) -> Vec<RawFd> {
    let mut list: Vec<libc::pollfd> = fds
        .iter()
        .map(|&fd| libc::pollfd {
            fd,
            events,
            revents: 0,
        })
        .collect();
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        // Rounded up, so the last fraction of a millisecond isn't spent spinning.
        let ms = left.as_micros().div_ceil(1000) as i32;
        let n = unsafe { libc::poll(list.as_mut_ptr(), list.len() as libc::nfds_t, ms) };
        if n > 0 {
            return list
                .iter()
                .filter(|p| p.revents != 0)
                .map(|p| p.fd)
                .collect();
        }
        let interrupted = n < 0 && io::Error::last_os_error().kind() == ErrorKind::Interrupted;
        if !interrupted {
            return Vec::new();
        }
    }
}

struct Answer {
    sequence: u16,
    from: IpAddr,
    /// 0, or the IP Helper status of a router's error.
    status: u32,
    ttl: Option<u8>,
    at: Instant,
}

/// The next answer waiting on a ping socket: an echo reply, or an error naming the echo it is
/// about.
fn answer(fd: RawFd, v6: bool, token: u64) -> Option<Answer> {
    loop {
        if let Some(m) = receive(fd, libc::MSG_ERRQUEUE) {
            let at = Instant::now();
            // The payload is the echo as it was sent, from its ICMP header on.
            if let (Some(e), Some(s)) = (m.error, m.data.get(6..8)) {
                return Some(Answer {
                    sequence: u16::from_be_bytes([s[0], s[1]]),
                    from: e.from?,
                    status: status(v6, e.kind, e.code),
                    ttl: None,
                    at,
                });
            }
            continue;
        }
        let m = match receive(fd, 0) {
            Some(m) => m,
            // An error queued since the first look also fails this read, once.
            None if io::Error::last_os_error().kind() != ErrorKind::WouldBlock => continue,
            None => return None,
        };
        let at = Instant::now();
        if m.data.get(8..16) != Some(&token.to_ne_bytes()) {
            continue;
        }
        return Some(Answer {
            sequence: u16::from_be_bytes([m.data[6], m.data[7]]),
            from: m.from?,
            status: 0,
            ttl: m.ttl,
            at,
        });
    }
}

struct SockError {
    from: Option<IpAddr>,
    kind: u8,
    code: u8,
}

struct Message {
    data: Vec<u8>,
    from: Option<IpAddr>,
    ttl: Option<u8>,
    error: Option<SockError>,
}

/// `recvmsg` with its control messages, never waiting.
/// https://man7.org/linux/man-pages/man7/ip.7.html (IP_RECVERR)
fn receive(fd: RawFd, flags: i32) -> Option<Message> {
    let mut data = [0u8; 256];
    // u64 for cmsghdr's alignment.
    let mut control = [0u64; 64];
    let mut from: libc::sockaddr_storage = unsafe { zeroed() };
    let mut iov = libc::iovec {
        iov_base: data.as_mut_ptr().cast(),
        iov_len: data.len(),
    };
    // Zeroed, not a literal: musl's msghdr has private padding.
    let mut msg: libc::msghdr = unsafe { zeroed() };
    msg.msg_name = (&raw mut from).cast();
    msg.msg_namelen = size_of::<libc::sockaddr_storage>() as libc::socklen_t;
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = control.as_mut_ptr().cast();
    msg.msg_controllen = size_of_val(&control) as _;
    let n = unsafe { libc::recvmsg(fd, &mut msg, flags | libc::MSG_DONTWAIT) };
    let n = usize::try_from(n).ok()?;
    let mut out = Message {
        data: data[..n].to_vec(),
        from: unsafe { socket_ip(&raw const from) },
        ttl: None,
        error: None,
    };
    let mut c = unsafe { libc::CMSG_FIRSTHDR(&msg) };
    while let Some(h) = unsafe { c.as_ref() } {
        let body = unsafe { libc::CMSG_DATA(c) };
        match (h.cmsg_level, h.cmsg_type) {
            (libc::SOL_IP, libc::IP_TTL) | (libc::SOL_IPV6, libc::IPV6_HOPLIMIT) => {
                let ttl = unsafe { body.cast::<i32>().read_unaligned() };
                out.ttl = u8::try_from(ttl).ok();
            }
            (libc::SOL_IP, libc::IP_RECVERR) | (libc::SOL_IPV6, libc::IPV6_RECVERR) => {
                let e = unsafe { body.cast::<libc::sock_extended_err>().read_unaligned() };
                // The router's address follows the struct.
                let offender = unsafe { body.add(size_of::<libc::sock_extended_err>()) };
                out.error = Some(SockError {
                    from: unsafe { socket_ip(offender.cast()) },
                    kind: e.ee_type,
                    code: e.ee_code,
                });
            }
            _ => {}
        }
        c = unsafe { libc::CMSG_NXTHDR(&msg, c) };
    }
    Some(out)
}

/// # Safety
/// `sa` points to a socket address as long as its family's.
unsafe fn socket_ip(sa: *const libc::sockaddr_storage) -> Option<IpAddr> {
    let family = unsafe { sa.cast::<libc::sa_family_t>().read_unaligned() };
    match i32::from(family) {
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

/// An ICMP error's type and code as the IP Helper status `icmp_status` names, so a log reads
/// the same on every platform.
/// https://www.iana.org/assignments/icmp-parameters, https://www.iana.org/assignments/icmpv6-parameters
fn status(v6: bool, kind: u8, code: u8) -> u32 {
    match (v6, kind, code) {
        (false, 11, 0) | (true, 3, 0) => 11013,
        (false, 11, _) | (true, 3, _) => 11014,
        (false, 3, 0) | (true, 1, 0) => 11002,
        (false, 3, 1) | (true, 1, 3) => 11003,
        (false, 3, 2) => 11004,
        (false, 3, 3) | (true, 1, 4) => 11005,
        (false, 3, 4) | (true, 2, _) => 11009,
        (false, 12, _) | (true, 4, _) => 11015,
        (true, 1, 2) => 11045,
        _ => 11040,
    }
}

/// TTL-limited connects, whose routers' answers come back on each socket's error queue.
/// https://man7.org/linux/man-pages/man7/tcp.7.html (IP_RECVERR)
pub fn tcp_trace(
    via: Option<&Link>,
    ip: Ipv4Addr,
    port: u16,
    max_ttl: u8,
    timeout: Duration,
) -> Vec<Hop> {
    let to = SockAddr::from(SocketAddr::from((ip, port)));
    let mut hops: Vec<Hop> = (1..=max_ttl)
        .map(|ttl| Hop {
            ttl,
            addr: None,
            rtt_ms: None,
            reached: false,
        })
        .collect();
    let open = |ttl: u8| -> io::Result<Socket> {
        let s = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP))?;
        leave_from(&s, via, ip.into())?;
        s.set_ttl_v4(u32::from(ttl))?;
        s.set_nonblocking(true)?;
        set(s.as_raw_fd(), libc::SOL_IP, libc::IP_RECVERR, 1i32);
        Ok(s)
    };
    let mut waiting: Vec<(usize, Socket, Instant)> = Vec::new();
    for (i, hop) in hops.iter_mut().enumerate() {
        let Ok(s) = open(hop.ttl) else { continue };
        let start = Instant::now();
        match s.connect(&to) {
            Ok(()) => (hop.addr, hop.reached) = (Some(ip.into()), true),
            Err(e) if e.raw_os_error() == Some(libc::EINPROGRESS) => waiting.push((i, s, start)),
            Err(_) => {}
        }
    }
    let deadline = Instant::now() + timeout;
    while !waiting.is_empty() {
        let fds: Vec<RawFd> = waiting.iter().map(|(_, s, _)| s.as_raw_fd()).collect();
        let ready = poll(&fds, libc::POLLOUT, deadline);
        if ready.is_empty() {
            break;
        }
        waiting.retain(|(i, s, start)| {
            if !ready.contains(&s.as_raw_fd()) {
                return true;
            }
            let rtt = Some(crate::net::ms(start.elapsed()));
            let hop = &mut hops[*i];
            let router = receive(s.as_raw_fd(), libc::MSG_ERRQUEUE).and_then(|m| m.error?.from);
            let refused = |e: io::Error| e.kind() == ErrorKind::ConnectionRefused;
            if let Some(from) = router {
                (hop.addr, hop.rtt_ms) = (Some(from), rtt);
            } else if s.take_error().is_ok_and(|e| e.is_none_or(refused)) {
                (hop.addr, hop.rtt_ms, hop.reached) = (Some(ip.into()), rtt, true);
            }
            false
        });
    }
    hops
}

/// TLS with the distribution's own certificate store.
fn tls() -> Arc<ClientConfig> {
    static CONFIG: OnceLock<Arc<ClientConfig>> = OnceLock::new();
    CONFIG
        .get_or_init(|| {
            let mut roots = rustls::RootCertStore::empty();
            // With no store every handshake fails, which `probe` reports as a TLS failure.
            roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
            Arc::new(client(roots))
        })
        .clone()
}

fn client(roots: rustls::RootCertStore) -> ClientConfig {
    ClientConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
        .with_safe_default_protocol_versions()
        .expect("the provider supports TLS 1.2 and 1.3")
        .with_root_certificates(roots)
        .with_no_client_auth()
}

/// One `HEAD` on a fresh connection, straight to the server: unlike WinHTTP on Windows, it
/// follows no proxy setting.
pub fn http(url: &Url, timeout: Duration) -> Sent<HttpAnswer> {
    match request("HEAD", url, timeout, tls()) {
        Ok((answer, _)) => Sent::Reply(answer),
        Err(e) => e,
    }
}

/// The body of a `GET` of an `https://` URL; `None` unless the server answers 200.
pub fn https_get(url: &str, timeout: Duration) -> Option<String> {
    let (answer, response) = request("GET", &Url::parse(url)?, timeout, tls()).ok()?;
    let body = response.windows(4).position(|w| w == b"\r\n\r\n")? + 4;
    (answer.status == 200)
        .then(|| String::from_utf8(response[body..].to_vec()).ok())
        .flatten()
}

// The error is the outcome itself, once per request; boxing it would only cost a line at each `?`.
#[allow(clippy::result_large_err)]
fn request(
    verb: &str,
    url: &Url,
    timeout: Duration,
    tls: Arc<ClientConfig>,
) -> Result<(HttpAnswer, Vec<u8>), Sent<HttpAnswer>> {
    let lost = |_| Sent::Lost;
    let start = Instant::now();
    let deadline = start + timeout;
    let to = (url.host.as_str(), url.port)
        .to_socket_addrs()
        .map_err(lost)?
        .next()
        .ok_or(Sent::Lost)?;
    let resolved = Instant::now();
    let left = deadline.saturating_duration_since(resolved);
    if left.is_zero() {
        return Err(Sent::Lost);
    }
    let tcp = TcpStream::connect_timeout(&to, left).map_err(|e| crate::net::refused(&e))?;
    let _ = tcp.set_nodelay(true);
    let mut stream = Deadline { tcp, deadline };
    let connected = Instant::now();
    let text = format!(
        "{verb} {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: blinkengraphs/{}\r\nConnection: close\r\n\r\n",
        url.path,
        url.server_name(),
        env!("CARGO_PKG_VERSION"),
    );
    let mut shaken = None;
    let (sent, first, response) = if url.tls {
        let name = ServerName::try_from(url.host.clone()).map_err(|_| Sent::Failed)?;
        let mut session = ClientConnection::new(tls, name).map_err(|_| Sent::Failed)?;
        while session.is_handshaking() {
            session.complete_io(&mut stream).map_err(|e| {
                // rustls reports its own errors, a bad certificate among them, as InvalidData.
                if e.kind() == ErrorKind::InvalidData {
                    Sent::Failed
                } else {
                    Sent::Lost
                }
            })?;
        }
        shaken = Some(Instant::now());
        exchange(&mut rustls::Stream::new(&mut session, &mut stream), &text)
    } else {
        exchange(&mut stream, &text)
    }
    .map_err(lost)?;
    let line = String::from_utf8_lossy(&response);
    let mut words = line.split_whitespace();
    let version = words.next().and_then(|v| v.strip_prefix("HTTP/"));
    let status = words.next().and_then(|s| s.parse().ok());
    let (Some(version), Some(status)) = (version, status) else {
        return Err(Sent::Lost);
    };
    Ok((
        HttpAnswer {
            rtt: first - start,
            status,
            version: Some(version.into()),
            timing: Some(HttpTiming {
                dns: url
                    .host
                    .parse::<IpAddr>()
                    .is_err()
                    .then(|| resolved - start),
                connect: Some(connected - resolved),
                tls: shaken.map(|t| t - connected),
                request_sent: Some(sent - shaken.unwrap_or(connected)),
                first_byte: Some(first - sent),
            }),
        },
        response,
    ))
}

/// Sends `text` and reads what comes back, up to 16 KiB: when it was sent, when the first of
/// the answer came, and the answer.
fn exchange(s: &mut (impl Read + Write), text: &str) -> io::Result<(Instant, Instant, Vec<u8>)> {
    s.write_all(text.as_bytes())?;
    s.flush()?;
    let sent = Instant::now();
    let mut out = Vec::new();
    let mut first = None;
    let mut buf = [0u8; 4096];
    while out.len() < 16 * 1024 {
        match s.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                first.get_or_insert_with(Instant::now);
                out.extend_from_slice(&buf[..n]);
            }
            // Many servers close without TLS's goodbye; what arrived still counts.
            Err(_) if first.is_some() => break,
            Err(e) => return Err(e),
        }
        if text.starts_with("HEAD") && out.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
    }
    let first = first.ok_or(ErrorKind::UnexpectedEof)?;
    Ok((sent, first, out))
}

/// A socket whose reads and writes all end by one deadline.
struct Deadline {
    tcp: TcpStream,
    deadline: Instant,
}

impl Deadline {
    fn left(&self) -> io::Result<Option<Duration>> {
        let left = self.deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(ErrorKind::TimedOut.into());
        }
        Ok(Some(left))
    }
}

impl Read for Deadline {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.tcp.set_read_timeout(self.left()?)?;
        self.tcp.read(buf)
    }
}

impl Write for Deadline {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.tcp.set_write_timeout(self.left()?)?;
        self.tcp.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.tcp.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    const T: Duration = Duration::from_secs(2);

    #[test]
    fn the_resolver_is_the_first_server_that_parses() {
        let text = "# nameserver 192.0.2.9\nsearch lan\nnameserver fe80::1%eth0\nnameserver 192.0.2.53\nnameserver 192.0.2.54\n";
        assert_eq!(nameserver(text), Some("192.0.2.53".parse().unwrap()));
        assert_eq!(nameserver("search lan\n"), None);
    }

    #[test]
    fn icmp_errors_get_the_names_the_log_uses() {
        let name = |v6, kind, code| crate::icmp_status(status(v6, kind, code));
        assert_eq!(name(false, 11, 0), "ttl_expired");
        assert_eq!(name(true, 3, 0), "ttl_expired");
        assert_eq!(name(false, 3, 1), "dest_host_unreachable");
        assert_eq!(name(true, 1, 3), "dest_host_unreachable");
        assert_eq!(name(false, 3, 13), "dest_unreachable");
    }

    /// Skipped where `ping_group_range` leaves this user out, as in some containers.
    #[test]
    fn loopback_answers_a_batch() {
        if !may_ping() {
            return;
        }
        let to: IpAddr = Ipv4Addr::LOCALHOST.into();
        let got = echo(None, &[(to, 64), (to, 1)], T).unwrap();
        for e in got {
            let e = e.reply().expect("a reply");
            assert!(e.reached && e.from == to && e.rtt < T);
            assert_eq!(e.reply_ttl, Some(64));
        }
    }

    /// Skipped where the kernel has no IPv6 or this user may not ping.
    #[test]
    fn ipv6_loopback_answers() {
        let to: IpAddr = Ipv6Addr::LOCALHOST.into();
        if !may_ping() || UdpSocket::bind((to, 0)).is_err() {
            return;
        }
        let e = echo(None, &[(to, 64)], T).unwrap()[0]
            .reply()
            .expect("a reply");
        assert!(e.reached && e.from == to);
        assert_eq!(e.reply_ttl, Some(64));
    }

    #[test]
    fn a_tcp_trace_reaches_a_listener_and_a_closed_port() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let hops = tcp_trace(None, Ipv4Addr::LOCALHOST, port, 2, T);
        assert!(hops.iter().all(|h| h.reached), "{hops:?}");
        drop(l);
        let hops = tcp_trace(None, Ipv4Addr::LOCALHOST, port, 1, T);
        assert!(hops[0].reached, "a reset is an answer: {hops:?}");
    }

    fn serve(reply: &'static [u8]) -> Url {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        std::thread::spawn(move || {
            let (mut c, _) = l.accept().unwrap();
            let _ = c.read(&mut [0u8; 1024]);
            c.write_all(reply).unwrap();
        });
        Url::parse(&format!("http://{addr}/")).unwrap()
    }

    #[test]
    fn a_request_reads_the_status_line_and_times_each_phase() {
        let url = serve(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
        let a = http(&url, T).reply().unwrap();
        assert_eq!((a.status, a.version.as_deref()), (404, Some("1.1")));
        let t = a.timing.unwrap();
        assert!(t.dns.is_none() && t.tls.is_none());
        assert!(t.connect.unwrap() + t.first_byte.unwrap() <= a.rtt);
    }

    #[test]
    fn a_tls_failure_is_not_a_loss() {
        let mut url = serve(b"this is not TLS");
        url.tls = true;
        assert_eq!(http(&url, T), Sent::Failed);
    }

    #[test]
    fn silence_ends_at_the_timeout() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = Url::parse(&format!("http://{}/", l.local_addr().unwrap())).unwrap();
        let start = Instant::now();
        assert_eq!(http(&url, Duration::from_millis(200)), Sent::Lost);
        assert!(start.elapsed() < Duration::from_secs(1));
    }
}
