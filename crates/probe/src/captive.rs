//! Plain-HTTP `GET`s, which the Captive-portal member sends, and the OS's own captive signal
//! (spec `rules/verdict.md`, Captive portal signal). Plain HTTP because a portal can intercept
//! it but cannot answer HTTPS without a certificate error.

use crate::transport::{HttpGet, Sent};
use std::{
    io::{Read, Write},
    net::SocketAddr,
    time::{Duration, Instant},
};

/// Whether the OS reports a captive network.
pub fn os_says_captive() -> bool {
    #[cfg(windows)]
    return crate::win::captive_hint();
    #[cfg(not(windows))]
    false
}

/// The status and body length of an HTTP/1.x response; status 0 when it has no status line.
pub fn read_response(response: &[u8]) -> (u16, u64) {
    let split = response.windows(4).position(|w| w == b"\r\n\r\n");
    let head = String::from_utf8_lossy(&response[..split.unwrap_or(response.len())]);
    let status = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|c| c.parse().ok())
        .unwrap_or(0);
    let body = split.map_or(0, |i| response.len().saturating_sub(i + 4)) as u64;
    (status, body)
}

/// `GET url` over HTTP/1.1 to `to`, from `via`'s interface, read until the server closes.
pub fn get(
    via: Option<&model::Link>,
    to: SocketAddr,
    url: &crate::http::Url,
    timeout: Duration,
) -> Sent<HttpGet> {
    let start = Instant::now();
    let mut s = match crate::net::connect(via, to, timeout) {
        Ok(s) => s,
        Err(sent) => return sent,
    };
    let rtt = start.elapsed();
    let left = timeout.saturating_sub(rtt).max(Duration::from_millis(1));
    if s.set_read_timeout(Some(left)).is_err() || s.set_write_timeout(Some(left)).is_err() {
        return Sent::Lost;
    }
    let host = match url.host.parse::<std::net::Ipv6Addr>() {
        Ok(_) => format!("[{}]", url.host),
        Err(_) => url.host.clone(),
    };
    if write!(
        s,
        "GET {} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: blinkengraphs\r\nConnection: close\r\n\r\n",
        url.path
    )
    .is_err()
    {
        return Sent::Lost;
    }
    // A portal's page can be large; the status line and whether a body exists are enough.
    // Keep what arrived even if the connection then resets: portals close abruptly.
    let mut out = Vec::new();
    let mut buf = [0u8; 4096];
    let mut first = None;
    while out.len() < 16 * 1024 {
        match s.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                first.get_or_insert_with(|| start.elapsed());
                out.extend_from_slice(&buf[..n]);
            }
        }
    }
    let Some(rtt) = first else { return Sent::Lost };
    let (status, body_bytes) = read_response(&out);
    Sent::Reply(HttpGet {
        rtt,
        status,
        body_bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn reads_status_and_body_length() {
        assert_eq!(
            read_response(b"HTTP/1.1 204 No Content\r\nServer: cloudflare\r\n\r\n"),
            (204, 0)
        );
        assert_eq!(read_response(b"HTTP/1.1 200 OK\r\n\r\n<html>"), (200, 6));
        assert_eq!(read_response(b"garbage"), (0, 0));
    }

    fn serve(reply: &'static [u8]) -> (SocketAddr, crate::http::Url) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        std::thread::spawn(move || {
            let (mut c, _) = l.accept().unwrap();
            let mut req = Vec::new();
            let mut buf = [0u8; 1024];
            while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = c.read(&mut buf).unwrap();
                req.extend_from_slice(&buf[..n]);
            }
            c.write_all(reply).unwrap();
        });
        let url = crate::http::Url::parse(&format!("http://{addr}/generate_204")).unwrap();
        (addr, url)
    }

    #[test]
    fn gets_over_plain_http() {
        let t = Duration::from_secs(2);
        let (to, url) = serve(b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\n\r\n");
        let r = get(None, to, &url, t).reply().unwrap();
        assert_eq!((r.status, r.body_bytes), (204, 0));
        let (to, url) = serve(b"HTTP/1.1 200 OK\r\n\r\n<form>");
        let r = get(None, to, &url, t).reply().unwrap();
        assert_eq!((r.status, r.body_bytes), (200, 6));
    }

    #[test]
    fn no_answer_is_loss() {
        // Held, never accepted: a freed port can go to another test's listener meanwhile.
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let to = l.local_addr().unwrap();
        let url = crate::http::Url::parse(&format!("http://{to}/")).unwrap();
        assert!(
            get(None, to, &url, Duration::from_millis(500))
                .reply()
                .is_none()
        );
        drop(l);
    }
}
