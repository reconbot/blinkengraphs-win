use crate::{
    dns,
    transport::{DnsAnswer, Sent, TcpAnswer},
};
use model::Link;
use std::{
    hash::{BuildHasher, RandomState},
    io::ErrorKind,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket},
    time::{Duration, Instant},
};

/// A refused connection still proves the host answered, so it counts as a reply.
#[cfg(windows)]
pub fn tcp(via: Option<&Link>, addr: SocketAddr, timeout: Duration) -> Sent<TcpAnswer> {
    match crate::win::tcp_connect(via, addr, timeout, None) {
        crate::win::Connect::Reply(rtt) => Sent::Reply(TcpAnswer { rtt, open: true }),
        crate::win::Connect::Closed(rtt) => Sent::Reply(TcpAnswer { rtt, open: false }),
        crate::win::Connect::Denied => Sent::Denied,
        _ => Sent::Lost,
    }
}

/// Off Windows a socket follows the routing table; binding to a device needs root.
#[cfg(not(windows))]
pub fn tcp(via: Option<&Link>, addr: SocketAddr, timeout: Duration) -> Sent<TcpAnswer> {
    let _ = via;
    let start = Instant::now();
    let answer = |open| {
        Sent::Reply(TcpAnswer {
            rtt: start.elapsed(),
            open,
        })
    };
    match std::net::TcpStream::connect_timeout(&addr, timeout) {
        Ok(_) => answer(true),
        Err(e) if e.kind() == ErrorKind::ConnectionRefused => answer(false),
        Err(e) => refused(&e),
    }
}

/// A firewall that refuses the send outright (WFP's block gives `WSAEACCES`, 10013; research 08
/// §5) sent nothing, so it is `denied`, not loss (spec `rules/probe-stats.md`).
pub(crate) fn refused<T>(e: &std::io::Error) -> Sent<T> {
    if e.kind() == ErrorKind::PermissionDenied || e.raw_os_error() == Some(10013) {
        Sent::Denied
    } else {
        Sent::Lost
    }
}

/// On a connected UDP socket an ICMP port-unreachable surfaces as a reset (Windows) or refused (Unix)
/// on the next receive, which proves the host is up. Silence is loss: an open port that never replies
/// is indistinguishable from a dropped packet.
pub fn udp(via: Option<&Link>, addr: SocketAddr, timeout: Duration) -> Sent<Duration> {
    let Some(socket) = bound(via, addr) else {
        return Sent::Lost;
    };
    if let Err(e) = socket.connect(addr) {
        return refused(&e);
    }
    if socket.set_read_timeout(Some(timeout)).is_err() {
        return Sent::Lost;
    }
    let start = Instant::now();
    if let Err(e) = socket.send(b"blinkengraphs") {
        return refused(&e);
    }
    let mut buf = [0u8; 512];
    match socket.recv(&mut buf) {
        Ok(_) => Sent::Reply(start.elapsed()),
        Err(e)
            if matches!(
                e.kind(),
                ErrorKind::ConnectionReset | ErrorKind::ConnectionRefused
            ) =>
        {
            Sent::Reply(start.elapsed())
        }
        Err(_) => Sent::Lost,
    }
}

fn bound(via: Option<&Link>, addr: SocketAddr) -> Option<UdpSocket> {
    let local: IpAddr = match addr {
        SocketAddr::V4(_) => Ipv4Addr::UNSPECIFIED.into(),
        SocketAddr::V6(_) => Ipv6Addr::UNSPECIFIED.into(),
    };
    let socket = UdpSocket::bind((local, 0)).ok()?;
    #[cfg(windows)]
    if let Some(link) = via {
        use std::os::windows::io::AsRawSocket;
        crate::win::unicast_if(socket.as_raw_socket() as _, addr.is_ipv6(), link).then_some(())?;
    }
    #[cfg(not(windows))]
    let _ = via;
    Some(socket)
}

pub fn dns(via: Option<&Link>, addr: SocketAddr, timeout: Duration, name: &str) -> Sent<DnsAnswer> {
    let Some(socket) = bound(via, addr) else {
        return Sent::Lost;
    };
    if let Err(e) = socket.connect(addr) {
        return refused(&e);
    }
    let id = random_u16();
    let query = dns::encode_query(id, name);
    let start = Instant::now();
    let deadline = start + timeout;
    if let Err(e) = socket.send(&query) {
        return refused(&e);
    }
    let mut buf = [0u8; 512];
    loop {
        let Some(left) = deadline.checked_duration_since(Instant::now()) else {
            return Sent::Lost;
        };
        if left.is_zero() || socket.set_read_timeout(Some(left)).is_err() {
            return Sent::Lost;
        }
        match socket.recv(&mut buf) {
            Ok(n) => {
                if let Some(h) = dns::parse_response(&buf[..n]).filter(|h| h.id == id) {
                    return Sent::Reply(DnsAnswer {
                        rtt: start.elapsed(),
                        rcode: h.rcode,
                        answers: h.answers,
                        truncated: h.truncated,
                    });
                }
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(_) => return Sent::Lost,
        }
    }
}

fn random_u16() -> u16 {
    RandomState::new().hash_one(Instant::now()) as u16
}

/// RTTs are recorded in whole milliseconds, `⌊d + 0.5⌋` (spec `rules/probe-stats.md`).
pub fn ms(d: Duration) -> f32 {
    (d.as_secs_f64() * 1000.0 + 0.5).floor() as f32
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    const T: Duration = Duration::from_secs(1);

    #[test]
    fn udp_echo_counts_as_reply() {
        let server = UdpSocket::bind("127.0.0.1:0").unwrap();
        let addr = server.local_addr().unwrap();
        let echo = std::thread::spawn(move || {
            let mut buf = [0u8; 64];
            let (n, from) = server.recv_from(&mut buf).unwrap();
            server.send_to(&buf[..n], from).unwrap();
        });
        assert!(udp(None, addr, T).reply().is_some());
        echo.join().unwrap();
    }

    #[test]
    fn udp_closed_port_counts_as_reply() {
        let closed = UdpSocket::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        assert!(
            udp(None, closed, T).reply().is_some(),
            "port unreachable should prove the host answered"
        );
    }

    #[test]
    fn tcp_reply_from_listener() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        assert!(tcp(None, l.local_addr().unwrap(), T).reply().is_some());
    }

    #[test]
    fn tcp_refused_counts_as_reply() {
        let addr = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        assert!(tcp(None, addr, T).reply().is_some());
    }

    #[test]
    fn dns_reply_with_matching_id() {
        let server = UdpSocket::bind("127.0.0.1:0").unwrap();
        let addr = server.local_addr().unwrap();
        let echo = std::thread::spawn(move || {
            let mut buf = [0u8; 512];
            let (n, from) = server.recv_from(&mut buf).unwrap();
            let mut wrong = buf[..n].to_vec();
            wrong[0] ^= 0xff;
            wrong[2] |= 0x80;
            server.send_to(&wrong, from).unwrap();
            buf[2] |= 0x80;
            server.send_to(&buf[..n], from).unwrap();
        });
        assert!(dns(None, addr, T, "cloudflare.com").reply().is_some());
        echo.join().unwrap();
    }

    #[test]
    fn dns_silence_is_loss() {
        let server = UdpSocket::bind("127.0.0.1:0").unwrap();
        assert!(
            dns(
                None,
                server.local_addr().unwrap(),
                Duration::from_millis(100),
                "cloudflare.com"
            )
            .reply()
            .is_none()
        );
    }
}
