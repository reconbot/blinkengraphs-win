use crate::{trace::Hop, transport::Sent};
use model::{Link, LinkId, LinkKind};
use socket2::{Domain, Protocol, Socket, Type};
use std::{
    io::ErrorKind,
    mem::{size_of, zeroed},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4},
    os::windows::io::AsRawSocket,
    ptr::{null, null_mut},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, ERROR_BUFFER_OVERFLOW, ERROR_IO_PENDING, GetLastError, HANDLE,
        INVALID_HANDLE_VALUE, NO_ERROR, WAIT_OBJECT_0,
    },
    NetworkManagement::IpHelper::{
        GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_FRIENDLY_NAME,
        GAA_FLAG_SKIP_MULTICAST, GAA_FLAG_SKIP_UNICAST, GetAdaptersAddresses, GetBestRoute2,
        ICMP_ECHO_REPLY, ICMPV6_ECHO_REPLY_LH, IF_TYPE_ETHERNET_CSMACD, IF_TYPE_IEEE80211,
        IF_TYPE_PPP, IF_TYPE_PROP_VIRTUAL, IF_TYPE_TUNNEL, IP_ADAPTER_ADDRESSES_LH,
        IP_GENERAL_FAILURE, IP_OPTION_INFORMATION, IP_REQ_TIMED_OUT, Icmp6CreateFile,
        Icmp6ParseReplies, Icmp6SendEcho2, IcmpCloseHandle, IcmpCreateFile, IcmpParseReplies,
        IcmpSendEcho2Ex, MIB_IPFORWARD_ROW2,
    },
    NetworkManagement::Ndis::{IfOperStatusUp, NET_LUID_LH},
    Networking::WinSock::{
        AF_INET, AF_INET6, AF_UNSPEC, GetNameInfoW, ICMP_ERROR_INFO, IN_ADDR, IN_ADDR_0, IN6_ADDR,
        IN6_ADDR_0, IP_UNICAST_IF, IPPROTO_IP, IPPROTO_IPV6, IPPROTO_TCP, IPV6_UNICAST_IF,
        NI_MAXHOST, NI_NAMEREQD, SIO_TCP_INITIAL_RTO, SOCKADDR, SOCKADDR_IN, SOCKADDR_IN6,
        SOCKADDR_INET, SOCKET, TCP_FAIL_CONNECT_ON_ICMP_ERROR, TCP_ICMP_ERROR_INFO,
        TCP_INITIAL_RTO_NO_SYN_RETRANSMISSIONS, TCP_INITIAL_RTO_PARAMETERS, WSAIoctl, getsockopt,
        setsockopt,
    },
    System::Threading::{CreateEventW, WaitForMultipleObjects},
};

pub use windows_sys::Win32::NetworkManagement::IpHelper::IP_SUCCESS;

const PAYLOAD: [u8; 32] = [0; 32];
// ICMP_ECHO_REPLY + payload + 8 bytes of ICMP error data + IO_STATUS_BLOCK, per the IcmpSendEcho2 docs; plus slack for quoted headers.
const REPLY_WORDS: usize = (size_of::<ICMP_ECHO_REPLY>() + PAYLOAD.len() + 8 + 16 + 128) / 8;
const MAXIMUM_WAIT_OBJECTS: usize = 64;
const GRACE: Duration = Duration::from_millis(250);

pub struct Echo {
    pub from: IpAddr,
    pub status: u32,
    pub rtt: Duration,
    pub reply_ttl: Option<u8>,
}

/// ICMP handles for IPv4 and, when the IPv6 stack is present, IPv6.
pub struct Icmp {
    v4: HANDLE,
    v6: Option<HANDLE>,
}

// The ICMP handles are kernel object handles, usable from any thread, and each batch
// brings its own events and buffers, so concurrent batches don't share state.
unsafe impl Send for Icmp {}
unsafe impl Sync for Icmp {}

impl Drop for Icmp {
    fn drop(&mut self) {
        unsafe { IcmpCloseHandle(self.v4) };
        if let Some(h) = self.v6 {
            unsafe { IcmpCloseHandle(h) };
        }
    }
}

fn valid(h: HANDLE) -> Option<HANDLE> {
    (h != INVALID_HANDLE_VALUE && !h.is_null()).then_some(h)
}

fn sockaddr_in6(ip: Ipv6Addr) -> SOCKADDR_IN6 {
    SOCKADDR_IN6 {
        sin6_family: AF_INET6,
        sin6_addr: IN6_ADDR {
            u: IN6_ADDR_0 { Byte: ip.octets() },
        },
        ..Default::default()
    }
}

struct Request {
    v6: bool,
    event: HANDLE,
    options: Box<IP_OPTION_INFORMATION>,
    // Icmp6SendEcho2 may read these after returning ERROR_IO_PENDING, like `options`.
    addrs: Box<[SOCKADDR_IN6; 2]>,
    reply: Box<[u64; REPLY_WORDS]>,
    sent: Instant,
    done: Option<Instant>,
    pending: bool,
    /// The error a send failed with at once.
    failed: Option<u32>,
}

impl Icmp {
    pub fn new() -> Option<Icmp> {
        Some(Icmp {
            v4: valid(unsafe { IcmpCreateFile() })?,
            v6: valid(unsafe { Icmp6CreateFile() }),
        })
    }

    /// Sends every `(destination, ttl)` echo at once and waits up to `timeout` for all of them.
    /// For IPv6 the TTL is the hop limit.
    /// https://learn.microsoft.com/windows/win32/api/icmpapi/nf-icmpapi-icmpsendecho2
    /// https://learn.microsoft.com/windows/win32/api/icmpapi/nf-icmpapi-icmp6sendecho2
    /// With `via`, echoes leave from its addresses. Under Windows' default strong host model a
    /// source address confines the route lookup to its interface (research 07 §3; unverified
    /// through a full-tunnel VPN).
    pub fn batch(
        &self,
        via: Option<&Link>,
        requests: &[(IpAddr, u8)],
        timeout: Duration,
    ) -> Vec<Sent<Echo>> {
        let source_v4 = via
            .and_then(|l| l.source_v4)
            .map_or(0, |a| u32::from_ne_bytes(a.octets()));
        let source_v6 = via
            .and_then(|l| l.source_v6)
            .unwrap_or(Ipv6Addr::UNSPECIFIED);
        let timeout_ms = timeout.as_millis().max(1) as u32;
        let mut reqs: Vec<Request> = requests
            .iter()
            .map(|&(dst, ttl)| {
                let mut r = Request {
                    v6: dst.is_ipv6(),
                    addrs: Box::new([SOCKADDR_IN6::default(); 2]),
                    event: unsafe { CreateEventW(null(), 1, 0, null()) },
                    options: Box::new(IP_OPTION_INFORMATION {
                        Ttl: ttl,
                        ..Default::default()
                    }),
                    reply: Box::new([0; REPLY_WORDS]),
                    sent: Instant::now(),
                    done: None,
                    pending: false,
                    failed: None,
                };
                if r.event.is_null() {
                    return r;
                }
                let rc = match dst {
                    IpAddr::V4(dst) => unsafe {
                        // Source 0 lets the stack pick, as IcmpSendEcho2 does.
                        IcmpSendEcho2Ex(
                            self.v4,
                            r.event,
                            None,
                            null(),
                            source_v4,
                            u32::from_ne_bytes(dst.octets()),
                            PAYLOAD.as_ptr().cast(),
                            PAYLOAD.len() as u16,
                            &*r.options,
                            r.reply.as_mut_ptr().cast(),
                            size_of::<[u64; REPLY_WORDS]>() as u32,
                            timeout_ms,
                        )
                    },
                    IpAddr::V6(dst) => {
                        let Some(h) = self.v6 else { return r };
                        // Source :: lets the stack pick the outgoing address.
                        r.addrs[0] = sockaddr_in6(source_v6);
                        r.addrs[1] = sockaddr_in6(dst);
                        unsafe {
                            Icmp6SendEcho2(
                                h,
                                r.event,
                                None,
                                null(),
                                &r.addrs[0],
                                &r.addrs[1],
                                PAYLOAD.as_ptr().cast(),
                                PAYLOAD.len() as u16,
                                &*r.options,
                                r.reply.as_mut_ptr().cast(),
                                size_of::<[u64; REPLY_WORDS]>() as u32,
                                timeout_ms,
                            )
                        }
                    }
                };
                if rc != 0 {
                    r.done = Some(Instant::now());
                } else {
                    let err = unsafe { GetLastError() };
                    r.pending = err == ERROR_IO_PENDING;
                    r.failed = (!r.pending).then_some(err);
                }
                r
            })
            .collect();

        // Wait for any, one at a time, so each reply gets its own sub-ms timestamp.
        let deadline = Instant::now() + timeout + GRACE;
        loop {
            let waiting: Vec<usize> = (0..reqs.len())
                .filter(|&i| reqs[i].pending)
                .take(MAXIMUM_WAIT_OBJECTS)
                .collect();
            if waiting.is_empty() {
                break;
            }
            let handles: Vec<HANDLE> = waiting.iter().map(|&i| reqs[i].event).collect();
            let left = deadline.saturating_duration_since(Instant::now());
            let rc = unsafe {
                WaitForMultipleObjects(
                    handles.len() as u32,
                    handles.as_ptr(),
                    0,
                    left.as_millis() as u32,
                )
            };
            let k = rc.wrapping_sub(WAIT_OBJECT_0) as usize;
            if k >= handles.len() {
                break;
            }
            let r = &mut reqs[waiting[k]];
            r.pending = false;
            r.done = Some(Instant::now());
        }

        reqs.into_iter()
            .map(|r| {
                unsafe { CloseHandle(r.event) };
                if r.pending {
                    // The driver may still write into these buffers; leaking is the only safe option.
                    Box::leak(r.reply);
                    Box::leak(r.options);
                    Box::leak(r.addrs);
                    return Sent::Lost;
                }
                // WFP's block fails the send with IP_GENERAL_FAILURE (research 08 §5).
                if r.failed == Some(IP_GENERAL_FAILURE) {
                    return Sent::Denied;
                }
                parse(r)
            })
            .collect()
    }
}

fn parse(mut r: Request) -> Sent<Echo> {
    let Some(done) = r.done else {
        return Sent::Lost;
    };
    let size = size_of::<[u64; REPLY_WORDS]>() as u32;
    let (n, from, status, coarse_ms, reply_ttl) = if r.v6 {
        let n = unsafe { Icmp6ParseReplies(r.reply.as_mut_ptr().cast(), size) };
        // The address struct is packed; read the reply unaligned.
        let reply: ICMPV6_ECHO_REPLY_LH = unsafe {
            r.reply
                .as_ptr()
                .cast::<ICMPV6_ECHO_REPLY_LH>()
                .read_unaligned()
        };
        let words = reply.Address.sin6_addr;
        let mut bytes = [0u8; 16];
        for (i, w) in words.iter().enumerate() {
            bytes[2 * i..2 * i + 2].copy_from_slice(&w.to_ne_bytes());
        }
        let from = Ipv6Addr::from(bytes);
        let addr_zero = from.is_unspecified();
        (
            n,
            (!addr_zero).then_some(IpAddr::V6(from)),
            reply.Status,
            reply.RoundTripTime,
            None,
        )
    } else {
        let n = unsafe { IcmpParseReplies(r.reply.as_mut_ptr().cast(), size) };
        let reply: ICMP_ECHO_REPLY = unsafe { r.reply.as_ptr().cast::<ICMP_ECHO_REPLY>().read() };
        let from =
            (reply.Address != 0).then(|| IpAddr::V4(Ipv4Addr::from(reply.Address.to_ne_bytes())));
        (
            n,
            from,
            reply.Status,
            reply.RoundTripTime,
            Some(reply.Options.Ttl),
        )
    };
    // The parse functions return 0 for error replies such as TTL expired, yet still fill in Status and Address.
    if status == IP_GENERAL_FAILURE {
        return Sent::Denied;
    }
    let Some(from) = from else {
        return Sent::Lost;
    };
    if n == 0 && (status == 0 || status == IP_REQ_TIMED_OUT) {
        return Sent::Lost;
    }
    let measured = done.duration_since(r.sent);
    let coarse = Duration::from_millis(coarse_ms.into());
    // A late wake-up (another reply was being handled) inflates `measured`; RoundTripTime is then closer.
    let rtt = if measured <= coarse + Duration::from_millis(1) {
        measured
    } else {
        coarse
    };
    Sent::Reply(Echo {
        from,
        status,
        rtt,
        reply_ttl,
    })
}

pub enum Connect {
    Reply(Duration),
    /// The host reset the connection: it answered, with the port closed.
    Closed(Duration),
    Icmp {
        from: Option<IpAddr>,
        after: Duration,
    },
    Lost,
    /// A firewall refused the connect (`WSAEACCES`; research 08 §5).
    Denied,
}

pub fn tcp_connect(
    via: Option<&Link>,
    addr: SocketAddr,
    timeout: Duration,
    ttl: Option<u8>,
) -> Connect {
    let Ok(socket) = Socket::new(Domain::for_address(addr), Type::STREAM, Some(Protocol::TCP))
    else {
        return Connect::Lost;
    };
    let raw = socket.as_raw_socket() as SOCKET;
    if via.is_some_and(|l| !unicast_if(raw, addr.is_ipv6(), l)) {
        return Connect::Lost;
    }
    // Windows retransmits the SYN after an RST for ~2 s, which would turn a closed port into a loss.
    // https://learn.microsoft.com/windows/win32/winsock/sio-tcp-initial-rto
    let rto = TCP_INITIAL_RTO_PARAMETERS {
        Rtt: u16::MAX,
        MaxSynRetransmissions: TCP_INITIAL_RTO_NO_SYN_RETRANSMISSIONS as u8,
    };
    let mut returned = 0u32;
    unsafe {
        WSAIoctl(
            raw,
            SIO_TCP_INITIAL_RTO,
            (&rto as *const TCP_INITIAL_RTO_PARAMETERS).cast(),
            size_of::<TCP_INITIAL_RTO_PARAMETERS>() as u32,
            null_mut(),
            0,
            &mut returned,
            null_mut(),
            None,
        )
    };
    if let Some(ttl) = ttl {
        let on: u32 = 1;
        let rc = unsafe {
            setsockopt(
                raw,
                IPPROTO_TCP,
                TCP_FAIL_CONNECT_ON_ICMP_ERROR,
                (&on as *const u32).cast(),
                4,
            )
        };
        if socket.set_ttl_v4(ttl.into()).is_err() || rc != 0 {
            return Connect::Lost;
        }
    }
    let start = Instant::now();
    match socket.connect_timeout(&addr.into(), timeout) {
        Ok(()) => Connect::Reply(start.elapsed()),
        Err(e) if e.kind() == ErrorKind::ConnectionRefused => Connect::Closed(start.elapsed()),
        Err(e) if matches!(crate::net::refused::<()>(&e), Sent::Denied) => Connect::Denied,
        Err(e) if ttl.is_some() && e.kind() != ErrorKind::TimedOut => Connect::Icmp {
            after: start.elapsed(),
            from: icmp_error_source(raw),
        },
        Err(_) => Connect::Lost,
    }
}

/// https://learn.microsoft.com/windows/win32/winsock/ipproto-tcp-socket-options (TCP_ICMP_ERROR_INFO, Windows 10 2004+)
fn icmp_error_source(raw: SOCKET) -> Option<IpAddr> {
    let mut info = ICMP_ERROR_INFO::default();
    let mut len = size_of::<ICMP_ERROR_INFO>() as i32;
    let rc = unsafe {
        getsockopt(
            raw,
            IPPROTO_TCP,
            TCP_ICMP_ERROR_INFO,
            (&mut info as *mut ICMP_ERROR_INFO).cast(),
            &mut len,
        )
    };
    if rc != 0 || len == 0 {
        return None;
    }
    sockaddr_inet(&info.srcaddress).filter(|a| !a.is_unspecified())
}

/// Unverified technique (ADR 0006); a hop whose ICMP error carries no source reports `addr: None`.
pub fn tcp_trace(
    via: Option<&Link>,
    ip: Ipv4Addr,
    port: u16,
    max_ttl: u8,
    timeout: Duration,
) -> Vec<Hop> {
    let addr = SocketAddr::V4(SocketAddrV4::new(ip, port));
    thread::scope(|s| {
        let handles: Vec<_> = (1..=max_ttl)
            .map(|ttl| {
                (
                    ttl,
                    s.spawn(move || tcp_connect(via, addr, timeout, Some(ttl))),
                )
            })
            .collect();
        handles
            .into_iter()
            .map(|(ttl, h)| {
                let (addr, rtt, reached) = match h.join().unwrap_or(Connect::Lost) {
                    Connect::Reply(d) | Connect::Closed(d) => (Some(IpAddr::V4(ip)), Some(d), true),
                    Connect::Icmp { from, after } => (from, Some(after), false),
                    Connect::Lost | Connect::Denied => (None, None, false),
                };
                Hop {
                    ttl,
                    addr,
                    rtt_ms: rtt.map(crate::net::ms),
                    reached,
                }
            })
            .collect()
    })
}

fn sockaddr_inet(a: &SOCKADDR_INET) -> Option<IpAddr> {
    unsafe {
        match a.si_family {
            AF_INET => Some(Ipv4Addr::from(a.Ipv4.sin_addr.S_un.S_addr.to_ne_bytes()).into()),
            AF_INET6 => Some(Ipv6Addr::from(a.Ipv6.sin6_addr.u.Byte).into()),
            _ => None,
        }
    }
}

/// The route the stack would use to reach `to`, if any.
pub(crate) fn route_to(to: IpAddr) -> Option<MIB_IPFORWARD_ROW2> {
    route_via(None, to)
}

/// The route to `to` through the interface `luid`, or through any when `None`.
fn route_via(luid: Option<u64>, to: IpAddr) -> Option<MIB_IPFORWARD_ROW2> {
    let mut dest = SOCKADDR_INET::default();
    match to {
        IpAddr::V4(a) => {
            dest.Ipv4 = SOCKADDR_IN {
                sin_family: AF_INET,
                sin_addr: IN_ADDR {
                    S_un: IN_ADDR_0 {
                        S_addr: u32::from_ne_bytes(a.octets()),
                    },
                },
                ..Default::default()
            }
        }
        IpAddr::V6(a) => dest.Ipv6 = sockaddr_in6(a),
    }
    let mut row: MIB_IPFORWARD_ROW2 = unsafe { zeroed() };
    let mut source = SOCKADDR_INET::default();
    let luid = luid.map(|v| NET_LUID_LH { Value: v });
    let luid_ptr = luid.as_ref().map_or(null(), |l| l as *const NET_LUID_LH);
    let rc = unsafe { GetBestRoute2(luid_ptr, 0, null(), &dest, 0, &mut row, &mut source) };
    (rc == NO_ERROR).then_some(row)
}

/// Whether `link` routes `to`: the best route constrained to its interface exists and leaves
/// through it. Unverified whether GetBestRoute2 errs or answers with another interface when
/// the one asked for has no route (research 07 §4), so the interface is checked as well.
pub(crate) fn routes(link: &Link, to: IpAddr) -> bool {
    route_via(Some(link.id.luid), to)
        .is_some_and(|r| unsafe { r.InterfaceLuid.Value } == link.id.luid)
}

/// Sends a socket's traffic out `link`'s interface. IPv4 takes the index in network byte
/// order, IPv6 in host order.
/// https://learn.microsoft.com/windows/win32/winsock/ipproto-ip-socket-options
pub(crate) fn unicast_if(raw: SOCKET, v6: bool, link: &Link) -> bool {
    let (level, name, index) = if v6 {
        (IPPROTO_IPV6, IPV6_UNICAST_IF, link.index_v6)
    } else {
        (IPPROTO_IP, IP_UNICAST_IF, link.index_v4.to_be())
    };
    if index == 0 {
        return false;
    }
    let rc = unsafe { setsockopt(raw, level, name, (&index as *const u32).cast(), 4) };
    rc == 0
}

/// Every adapter that is up and can reach beyond itself: it has a Gateway, or it carries a
/// default route on-link, as a VPN may.
/// https://learn.microsoft.com/windows/win32/api/iphlpapi/nf-iphlpapi-getadaptersaddresses
pub fn links() -> Vec<Link> {
    let default = default_route().map(|r| unsafe { r.InterfaceLuid.Value });
    let default_v6 =
        route_to("2606:4700:4700::1111".parse().unwrap()).map(|r| unsafe { r.InterfaceLuid.Value });
    let flags = GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST;
    let Some(buf) = adapters(flags) else {
        return vec![];
    };
    let mut out = Vec::new();
    let mut adapter = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
    while let Some(a) = unsafe { adapter.as_ref() } {
        adapter = a.Next;
        if a.OperStatus != IfOperStatusUp {
            continue;
        }
        let luid = unsafe { a.Luid.Value };
        let mut gateways = Vec::new();
        let mut g = a.FirstGatewayAddress;
        while let Some(e) = unsafe { g.as_ref() } {
            gateways.extend(socket_ip(e.Address.lpSockaddr));
            g = e.Next;
        }
        let mut unicast = Vec::new();
        let mut u = a.FirstUnicastAddress;
        while let Some(e) = unsafe { u.as_ref() } {
            unicast.extend(socket_ip(e.Address.lpSockaddr));
            u = e.Next;
        }
        let default_route = default == Some(luid) || default_v6 == Some(luid);
        let gateway = gateways
            .iter()
            .find(|g| g.is_ipv4())
            .or_else(|| gateways.first())
            .copied();
        if gateway.is_none() && !default_route {
            continue;
        }
        let kind = match a.IfType {
            IF_TYPE_ETHERNET_CSMACD => LinkKind::Ethernet,
            IF_TYPE_IEEE80211 => LinkKind::WiFi,
            // Wintun and WireGuard adapters report IF_TYPE_PROP_VIRTUAL (research 07 §4).
            IF_TYPE_PPP | IF_TYPE_PROP_VIRTUAL | IF_TYPE_TUNNEL => LinkKind::Vpn,
            _ => LinkKind::Other,
        };
        out.push(Link {
            id: LinkId {
                luid,
                gateway,
                gateway_mac: gateway.and_then(|g| gateway_mac(luid, g)),
            },
            alias: wide(a.FriendlyName),
            kind,
            index_v4: unsafe { a.Anonymous1.Anonymous.IfIndex },
            index_v6: a.Ipv6IfIndex,
            source_v4: unicast.iter().find_map(|u| match u {
                IpAddr::V4(v) if !v.is_link_local() => Some(*v),
                _ => None,
            }),
            source_v6: unicast.iter().find_map(|u| match u {
                IpAddr::V6(v) if (v.segments()[0] & 0xffc0) != 0xfe80 => Some(*v),
                _ => None,
            }),
            default_route,
        });
    }
    out
}

/// The Gateway's MAC address, from the neighbor table, or by resolving it when the table has
/// no entry. Neither needs admin. Once read it is kept for the process, so an entry that ages
/// out of the table doesn't rename the Link (spec `rules/history.md`, Links).
/// https://learn.microsoft.com/windows/win32/api/netioapi/nf-netioapi-getipnetentry2
fn gateway_mac(luid: u64, gateway: IpAddr) -> Option<[u8; 6]> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    /// MAC by (NET_LUID, Gateway).
    type Seen = Mutex<HashMap<(u64, IpAddr), [u8; 6]>>;
    static SEEN: OnceLock<Seen> = OnceLock::new();
    let seen = SEEN.get_or_init(Default::default);
    if let Some(mac) = seen.lock().unwrap().get(&(luid, gateway)) {
        return Some(*mac);
    }
    let mut row: windows_sys::Win32::NetworkManagement::IpHelper::MIB_IPNET_ROW2 =
        unsafe { zeroed() };
    match gateway {
        IpAddr::V4(a) => {
            row.Address.Ipv4 = SOCKADDR_IN {
                sin_family: AF_INET,
                sin_addr: IN_ADDR {
                    S_un: IN_ADDR_0 {
                        S_addr: u32::from_ne_bytes(a.octets()),
                    },
                },
                ..Default::default()
            }
        }
        IpAddr::V6(a) => row.Address.Ipv6 = sockaddr_in6(a),
    }
    row.InterfaceLuid = NET_LUID_LH { Value: luid };
    use windows_sys::Win32::NetworkManagement::IpHelper::{GetIpNetEntry2, ResolveIpNetEntry2};
    let found = unsafe { GetIpNetEntry2(&mut row) } == NO_ERROR
        || unsafe { ResolveIpNetEntry2(&mut row, null()) } == NO_ERROR;
    let mac: [u8; 6] = row.PhysicalAddress[..6].try_into().ok()?;
    // A zero address is an entry still being resolved, not a MAC.
    if !found || row.PhysicalAddressLength != 6 || mac == [0; 6] {
        return None;
    }
    seen.lock().unwrap().insert((luid, gateway), mac);
    Some(mac)
}

/// The adapter list, retried while it grows between the sizing call and the real one.
fn adapters(flags: u32) -> Option<Vec<u64>> {
    let mut size: u32 = 16 * 1024;
    for _ in 0..4 {
        let mut buf: Vec<u64> = vec![0; (size as usize).div_ceil(8)];
        let rc = unsafe {
            GetAdaptersAddresses(
                AF_UNSPEC as u32,
                flags,
                null(),
                buf.as_mut_ptr().cast(),
                &mut size,
            )
        };
        match rc {
            NO_ERROR => return Some(buf),
            ERROR_BUFFER_OVERFLOW => continue,
            _ => return None,
        }
    }
    None
}

fn socket_ip(sa: *const SOCKADDR) -> Option<IpAddr> {
    let family = unsafe { sa.as_ref() }?.sa_family;
    if family == AF_INET {
        let sin = unsafe { &*(sa as *const SOCKADDR_IN) };
        Some(Ipv4Addr::from(unsafe { sin.sin_addr.S_un.S_addr }.to_ne_bytes()).into())
    } else if family == AF_INET6 {
        let sin6 = unsafe { &*(sa as *const SOCKADDR_IN6) };
        Some(Ipv6Addr::from(unsafe { sin6.sin6_addr.u.Byte }).into())
    } else {
        None
    }
}

fn wide(p: windows_sys::core::PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    let len = (0..).take_while(|&i| unsafe { *p.add(i) } != 0).count();
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p, len) })
}

pub(crate) fn default_route() -> Option<MIB_IPFORWARD_ROW2> {
    route_to(IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)))
}

/// Whether the stack has a route for this IP version, i.e. the path can reach its Targets.
pub(crate) fn family_up(v6: bool) -> bool {
    let probe: IpAddr = if v6 {
        "2606:4700:4700::1111".parse().unwrap()
    } else {
        Ipv4Addr::new(1, 1, 1, 1).into()
    };
    route_to(probe).is_some()
}

/// https://learn.microsoft.com/windows/win32/api/netioapi/nf-netioapi-getbestroute2
pub fn gateway() -> Option<IpAddr> {
    sockaddr_inet(&default_route()?.NextHop).filter(|a| !a.is_unspecified())
}

/// First IPv4 DNS server of the adapter that carries the default route.
/// https://learn.microsoft.com/windows/win32/api/iphlpapi/nf-iphlpapi-getadaptersaddresses
pub fn system_resolver() -> Option<IpAddr> {
    let if_index = default_route()?.InterfaceIndex;
    let flags = GAA_FLAG_SKIP_UNICAST
        | GAA_FLAG_SKIP_ANYCAST
        | GAA_FLAG_SKIP_MULTICAST
        | GAA_FLAG_SKIP_FRIENDLY_NAME;
    let mut size: u32 = 16 * 1024;
    let mut buf: Vec<u64>;
    // The adapter list can grow between the sizing call and the real one.
    let mut tries = 0;
    loop {
        buf = vec![0; (size as usize).div_ceil(8)];
        let rc = unsafe {
            GetAdaptersAddresses(
                AF_UNSPEC as u32,
                flags,
                null(),
                buf.as_mut_ptr().cast(),
                &mut size,
            )
        };
        match rc {
            NO_ERROR => break,
            ERROR_BUFFER_OVERFLOW if tries < 3 => tries += 1,
            _ => return None,
        }
    }
    let mut adapter = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
    while let Some(a) = unsafe { adapter.as_ref() } {
        let index = unsafe { a.Anonymous1.Anonymous.IfIndex };
        if index == if_index || a.Ipv6IfIndex == if_index {
            let mut dns = a.FirstDnsServerAddress;
            while let Some(d) = unsafe { dns.as_ref() } {
                let sa = d.Address.lpSockaddr;
                if !sa.is_null() && unsafe { (*sa).sa_family } == AF_INET {
                    let sin = unsafe { &*(sa as *const SOCKADDR_IN) };
                    let ip = Ipv4Addr::from(unsafe { sin.sin_addr.S_un.S_addr }.to_ne_bytes());
                    return Some(ip.into());
                }
                dns = d.Next;
            }
            return None;
        }
        adapter = a.Next;
    }
    None
}

/// The PTR name for `addr`, or `None` when it has none.
/// https://learn.microsoft.com/windows/win32/api/ws2tcpip/nf-ws2tcpip-getnameinfow
pub fn reverse_dns(addr: IpAddr) -> Option<String> {
    // GetNameInfoW needs Winsock started; std starts it with its first socket.
    static WINSOCK: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    WINSOCK.get_or_init(|| drop(std::net::UdpSocket::bind("127.0.0.1:0")));

    let mut host = [0u16; NI_MAXHOST as usize];
    let rc = match addr {
        IpAddr::V4(a) => {
            let sa = SOCKADDR_IN {
                sin_family: AF_INET,
                sin_addr: IN_ADDR {
                    S_un: IN_ADDR_0 {
                        S_addr: u32::from_ne_bytes(a.octets()),
                    },
                },
                ..Default::default()
            };
            unsafe {
                GetNameInfoW(
                    (&raw const sa).cast::<SOCKADDR>(),
                    size_of::<SOCKADDR_IN>() as i32,
                    host.as_mut_ptr(),
                    host.len() as u32,
                    null_mut(),
                    0,
                    NI_NAMEREQD as i32,
                )
            }
        }
        IpAddr::V6(a) => {
            let sa = sockaddr_in6(a);
            unsafe {
                GetNameInfoW(
                    (&raw const sa).cast::<SOCKADDR>(),
                    size_of::<SOCKADDR_IN6>() as i32,
                    host.as_mut_ptr(),
                    host.len() as u32,
                    null_mut(),
                    0,
                    NI_NAMEREQD as i32,
                )
            }
        }
    };
    if rc != 0 {
        return None;
    }
    let len = host.iter().position(|&c| c == 0).unwrap_or(host.len());
    Some(String::from_utf16_lossy(&host[..len]))
}

/// Windows' own verdict that the network is captive (Windows 10 2004 and later).
/// https://learn.microsoft.com/windows/win32/api/netioapi/nf-netioapi-getnetworkconnectivityhint
pub(crate) fn captive_hint() -> bool {
    use windows_sys::Win32::{
        NetworkManagement::IpHelper::GetNetworkConnectivityHint,
        Networking::WinSock::{
            NL_NETWORK_CONNECTIVITY_HINT, NetworkConnectivityLevelHintConstrainedInternetAccess,
        },
    };
    let mut hint: NL_NETWORK_CONNECTIVITY_HINT = unsafe { std::mem::zeroed() };
    let ok = unsafe { GetNetworkConnectivityHint(&mut hint) } == 0;
    ok && hint.ConnectivityLevel == NetworkConnectivityLevelHintConstrainedInternetAccess
}

/// The body of a `GET` of an `https://` URL, through WinHTTP: Windows' own TLS, certificate
/// store and proxy settings, and no TLS library in the exe (ADR 0007). `None` unless the
/// server answers 200.
/// https://learn.microsoft.com/windows/win32/winhttp/winhttp-sessions-overview
pub fn https_get(url: &str, timeout: Duration) -> Option<String> {
    use windows_sys::Win32::Networking::WinHttp::*;
    struct Handle(*mut core::ffi::c_void);
    impl Drop for Handle {
        fn drop(&mut self) {
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }
    let open = |h: *mut core::ffi::c_void| (!h.is_null()).then(|| Handle(h));
    let w = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let rest = url.strip_prefix("https://")?;
    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let path = if path.is_empty() { "/" } else { path };
    let (agent, host, verb, path) = (w("blinkengraphs"), w(host), w("GET"), w(path));
    let session = open(unsafe {
        WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            null(),
            null(),
            0,
        )
    })?;
    let ms = timeout.as_millis().min(i32::MAX as u128) as i32;
    unsafe { WinHttpSetTimeouts(session.0, ms, ms, ms, ms) };
    let connect =
        open(unsafe { WinHttpConnect(session.0, host.as_ptr(), INTERNET_DEFAULT_HTTPS_PORT, 0) })?;
    let request = open(unsafe {
        WinHttpOpenRequest(
            connect.0,
            verb.as_ptr(),
            path.as_ptr(),
            null(),
            null(),
            null(),
            WINHTTP_FLAG_SECURE,
        )
    })?;
    let sent = unsafe { WinHttpSendRequest(request.0, null(), 0, null(), 0, 0, 0) } != 0
        && unsafe { WinHttpReceiveResponse(request.0, null_mut()) } != 0;
    if !sent {
        return None;
    }
    let mut status: u32 = 0;
    let mut len = size_of::<u32>() as u32;
    let ok = unsafe {
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&mut status as *mut u32).cast(),
            &mut len,
            null_mut(),
        )
    } != 0;
    if !ok || status != 200 {
        return None;
    }
    // The body is one address and a newline; anything long is not an answer.
    let mut body = Vec::new();
    let mut buf = [0u8; 512];
    while body.len() < 4096 {
        let mut n = 0u32;
        let read = unsafe {
            WinHttpReadData(request.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut n)
        } != 0;
        if !read || n == 0 {
            break;
        }
        body.extend_from_slice(&buf[..n as usize]);
    }
    String::from_utf8(body).ok()
}

/// One `HEAD` through WinHTTP, in a session of its own so no pooled connection is reused: the
/// time covers the TCP connect, TLS and the server's answer, as a browser's first request does.
/// Any status is a reply. WinHTTP follows the system proxy, as the user's own requests do.
/// https://learn.microsoft.com/windows/win32/winhttp/winhttp-sessions-overview
pub fn http(url: &crate::http::Url, timeout: Duration) -> Sent<crate::transport::HttpAnswer> {
    use windows_sys::Win32::Networking::WinHttp::*;
    struct Handle(*mut core::ffi::c_void);
    impl Drop for Handle {
        fn drop(&mut self) {
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }
    let open = |h: *mut core::ffi::c_void| (!h.is_null()).then(|| Handle(h));
    let w = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (agent, host, verb, path) = (
        w(concat!("blinkengraphs/", env!("CARGO_PKG_VERSION"))),
        w(&url.host),
        w("HEAD"),
        w(&url.path),
    );
    let Some(session) = open(unsafe {
        WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            null(),
            null(),
            0,
        )
    }) else {
        return Sent::Lost;
    };
    let ms = timeout.as_millis().clamp(1, i32::MAX as u128) as i32;
    unsafe { WinHttpSetTimeouts(session.0, ms, ms, ms, ms) };
    let start = Instant::now();
    let Some(connect) = open(unsafe { WinHttpConnect(session.0, host.as_ptr(), url.port, 0) })
    else {
        return Sent::Lost;
    };
    let flags = if url.tls { WINHTTP_FLAG_SECURE } else { 0 };
    let Some(request) = open(unsafe {
        WinHttpOpenRequest(
            connect.0,
            verb.as_ptr(),
            path.as_ptr(),
            null(),
            null(),
            null(),
            flags,
        )
    }) else {
        return Sent::Lost;
    };
    let answered = unsafe { WinHttpSendRequest(request.0, null(), 0, null(), 0, 0, 0) } != 0
        && unsafe { WinHttpReceiveResponse(request.0, null_mut()) } != 0;
    if !answered {
        return if tls_failed(unsafe { GetLastError() }) {
            Sent::Failed
        } else {
            Sent::Lost
        };
    }
    let rtt = start.elapsed();
    let mut status: u32 = 0;
    let mut len = size_of::<u32>() as u32;
    unsafe {
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&mut status as *mut u32).cast(),
            &mut len,
            null_mut(),
        )
    };
    Sent::Reply(crate::transport::HttpAnswer {
        rtt,
        status: status as u16,
        version: http_version(request.0),
        timing: http_timing(request.0),
    })
}

/// A TLS handshake or certificate failure: `failed`, not a loss (spec `rules/probe-group.md`).
/// WinHttpSendRequest and WinHttpReceiveResponse document SECURE_FAILURE for certificate
/// errors; the specific codes are kept in case a build returns one. CONNECTION_ERROR is left
/// out: a reset connection returns it too.
/// https://learn.microsoft.com/windows/win32/winhttp/error-messages
fn tls_failed(code: u32) -> bool {
    use windows_sys::Win32::Networking::WinHttp::*;
    [
        ERROR_WINHTTP_SECURE_FAILURE,
        ERROR_WINHTTP_SECURE_CHANNEL_ERROR,
        ERROR_WINHTTP_SECURE_INVALID_CA,
        ERROR_WINHTTP_SECURE_CERT_CN_INVALID,
        ERROR_WINHTTP_SECURE_CERT_DATE_INVALID,
        ERROR_WINHTTP_SECURE_INVALID_CERT,
        ERROR_WINHTTP_SECURE_CERT_REVOKED,
        ERROR_WINHTTP_SECURE_CERT_REV_FAILED,
        ERROR_WINHTTP_SECURE_CERT_WRONG_USAGE,
    ]
    .contains(&code)
}

/// HTTP/2 or 3 when WinHTTP negotiated one, else the status line's `HTTP/1.x`.
/// https://learn.microsoft.com/windows/win32/winhttp/option-flags (WINHTTP_OPTION_HTTP_PROTOCOL_USED)
fn http_version(request: *mut core::ffi::c_void) -> Option<String> {
    use windows_sys::Win32::Networking::WinHttp::*;
    let mut used: u32 = 0;
    let mut len = size_of::<u32>() as u32;
    let ok = unsafe {
        WinHttpQueryOption(
            request,
            WINHTTP_OPTION_HTTP_PROTOCOL_USED,
            (&mut used as *mut u32).cast(),
            &mut len,
        )
    } != 0;
    if ok && used & WINHTTP_PROTOCOL_FLAG_HTTP3 != 0 {
        return Some("3".into());
    }
    if ok && used & WINHTTP_PROTOCOL_FLAG_HTTP2 != 0 {
        return Some("2".into());
    }
    let mut buf = [0u16; 32];
    let mut len = size_of_val(&buf) as u32;
    let ok = unsafe {
        WinHttpQueryHeaders(
            request,
            WINHTTP_QUERY_VERSION,
            null(),
            buf.as_mut_ptr().cast(),
            &mut len,
            null_mut(),
        )
    } != 0;
    let text = String::from_utf16_lossy(&buf[..(len as usize / 2).min(buf.len())]);
    ok.then(|| text.trim_start_matches("HTTP/").to_string())
        .filter(|v| !v.is_empty())
}

/// Each phase's duration from WINHTTP_OPTION_REQUEST_TIMES, whose entries are performance
/// counter ticks, or 0 for a phase that didn't happen (Windows 10 1903+).
/// https://learn.microsoft.com/windows/win32/api/winhttp/ns-winhttp-winhttp_request_times
fn http_timing(request: *mut core::ffi::c_void) -> Option<crate::transport::HttpTiming> {
    use windows_sys::Win32::{
        Networking::WinHttp::*, System::Performance::QueryPerformanceFrequency,
    };
    let mut times: WINHTTP_REQUEST_TIMES = unsafe { core::mem::zeroed() };
    let mut len = size_of::<WINHTTP_REQUEST_TIMES>() as u32;
    let ok = unsafe {
        WinHttpQueryOption(
            request,
            WINHTTP_OPTION_REQUEST_TIMES,
            (&mut times as *mut WINHTTP_REQUEST_TIMES).cast(),
            &mut len,
        )
    } != 0;
    let mut freq = 0i64;
    if !ok || unsafe { QueryPerformanceFrequency(&mut freq) } == 0 || freq <= 0 {
        return None;
    }
    let n = (times.cTimes as usize).min(times.rgullTimes.len());
    let at = |e: WINHTTP_REQUEST_TIME_ENTRY| {
        times.rgullTimes[..n]
            .get(e as usize)
            .copied()
            .filter(|t| *t != 0)
    };
    let span = |from: WINHTTP_REQUEST_TIME_ENTRY, to: WINHTTP_REQUEST_TIME_ENTRY| {
        let (a, b) = (at(from)?, at(to)?);
        (b >= a).then(|| Duration::from_secs_f64((b - a) as f64 / freq as f64))
    };
    // TLS 1.3 finishes in fewer legs than 1.2; the handshake ends with its last leg.
    let tls_end = [
        WinHttpTlsHandshakeClientLeg3End,
        WinHttpTlsHandshakeClientLeg2End,
        WinHttpTlsHandshakeClientLeg1End,
    ]
    .into_iter()
    .find(|e| at(*e).is_some());
    Some(crate::transport::HttpTiming {
        dns: span(WinHttpNameResolutionStart, WinHttpNameResolutionEnd),
        connect: span(
            WinHttpConnectionEstablishmentStart,
            WinHttpConnectionEstablishmentEnd,
        ),
        tls: tls_end.and_then(|end| span(WinHttpTlsHandshakeClientLeg1Start, end)),
        request_sent: span(WinHttpSendRequestStart, WinHttpSendRequestEnd),
        first_byte: span(WinHttpSendRequestEnd, WinHttpReceiveResponseHeadersEnd),
    })
}
