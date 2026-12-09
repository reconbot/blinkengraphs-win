//! `http://` and `https://` Targets: a whole request on a fresh connection, timed to the
//! response's headers. The time includes the name lookup (usually cached), TCP, TLS and the
//! server's answer.

/// The parts of an `http://` or `https://` URL a request needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Url {
    pub tls: bool,
    /// Without brackets, for an IPv6 literal.
    pub host: String,
    pub port: u16,
    /// From the first `/`, or `/`.
    pub path: String,
}

impl Url {
    pub fn parse(url: &str) -> Option<Url> {
        let (tls, rest) = if let Some(r) = url.strip_prefix("https://") {
            (true, r)
        } else {
            (false, url.strip_prefix("http://")?)
        };
        let (authority, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
        let (host, port) = if let Some(v6) = authority.strip_prefix('[') {
            let (h, after) = v6.split_once(']')?;
            (h, after.strip_prefix(':'))
        } else {
            match authority.rsplit_once(':') {
                Some((h, p)) => (h, Some(p)),
                None => (authority, None),
            }
        };
        let port = match port {
            Some(p) => p.parse().ok().filter(|p| *p > 0)?,
            None if tls => 443,
            None => 80,
        };
        (!host.is_empty()).then(|| Url {
            tls,
            host: host.to_string(),
            port,
            path: if path.is_empty() { "/" } else { path }.to_string(),
        })
    }

    /// The host as a URL writes it: an IPv6 literal in brackets. WinHTTP fails to connect to
    /// an unbracketed one, so .NET's WinHttpHandler brackets it too:
    /// https://github.com/dotnet/runtime/blob/main/src/libraries/System.Net.Http.WinHttpHandler/src/System/Net/Http/WinHttpHandler.cs
    pub fn server_name(&self) -> String {
        if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_split_into_host_port_and_path() {
        let u = |s| Url::parse(s).unwrap();
        assert_eq!(
            u("https://example.com"),
            Url {
                tls: true,
                host: "example.com".into(),
                port: 443,
                path: "/".into()
            }
        );
        assert_eq!(u("http://example.com:8080/a?b").port, 8080);
        assert_eq!(u("http://example.com:8080/a?b").path, "/a?b");
        assert_eq!(u("https://[2606:4700::1111]:8443/").host, "2606:4700::1111");
        assert_eq!(u("https://[2606:4700::1111]:8443/").port, 8443);
        assert_eq!(
            u("https://[2606:4700::1111]/").server_name(),
            "[2606:4700::1111]"
        );
        assert_eq!(u("https://1.1.1.1/").server_name(), "1.1.1.1");
        assert_eq!(Url::parse("ftp://x"), None);
        assert_eq!(Url::parse("https://"), None);
        assert_eq!(Url::parse("https://x:0"), None);
    }
}
