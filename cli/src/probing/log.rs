//! The probe log: a Result or Skipped record per target per round (spec `rules/records.md`),
//! as JSON Lines or CSV (ADR 0043).

use super::stats::{Detail, HopAnswer, Kind, PathHop, Reply};
use records::{At, RESULT_COLUMNS, Status};
use serde_json::{Map, Value, json};
use std::{
    io::{BufRead, Write},
    net::IpAddr,
    path::Path,
};

pub use records::Result as Record;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Csv,
    Jsonl,
}

impl Format {
    pub fn parse(s: &str) -> Result<Format, String> {
        match s {
            "csv" => Ok(Format::Csv),
            "jsonl" => Ok(Format::Jsonl),
            _ => Err(format!("{s}: the log format is csv or jsonl")),
        }
    }

    /// `flag` if given, else the file's extension.
    pub fn of(path: &Path, flag: Option<Format>) -> Result<Format, String> {
        if let Some(f) = flag {
            return Ok(f);
        }
        match path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
        {
            Some(e) if e == "csv" => Ok(Format::Csv),
            Some(e) if ["jsonl", "ndjson", "json"].contains(&e.as_str()) => Ok(Format::Jsonl),
            _ => Err(format!(
                "{}: name it .csv or .jsonl, or give --log-format",
                path.display()
            )),
        }
    }
}

/// `r` as one line of `format`, without its line break.
pub fn line(r: &Record, format: Format) -> String {
    match format {
        Format::Jsonl => r.json().to_string(),
        Format::Csv => r.csv().trim_end_matches('\n').to_string(),
    }
}

/// The CSV header line, without its line break.
pub fn header() -> String {
    RESULT_COLUMNS.join(",")
}

/// What a log held: the records `keep` admitted, and how many lines were in the format
/// before 8.0 (ADR 0032), which aren't replayed.
#[derive(Debug, Default)]
pub struct Read {
    pub records: Vec<Record>,
    pub old_lines: usize,
}

/// The records in a log that `keep` admits, one line at a time so only those are held.
/// Lines that aren't a record, or aren't UTF-8, are skipped. A CSV header may come again
/// part way, where a log written before 8.0 was appended to.
pub fn read(mut r: impl BufRead, format: Format, keep: impl Fn(&Record) -> bool) -> Read {
    let mut header: Option<Vec<String>> = None;
    let mut out = Read::default();
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match r.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let line = String::from_utf8_lossy(&buf);
        let line = line.trim_end_matches(['\n', '\r']);
        let record = match format {
            Format::Jsonl => match serde_json::from_str::<Value>(line) {
                Ok(v) if v.get("type").is_some() && v.get("record").is_none() => {
                    out.old_lines += 1;
                    None
                }
                Ok(v) => Record::from_json(&v),
                Err(_) => None,
            },
            Format::Csv => {
                if header.is_none() || line == header_line() {
                    header = Some(records::split(line));
                    continue;
                }
                let h = header.as_deref().unwrap_or_default();
                if h.first().map(String::as_str) == Some("type") {
                    out.old_lines += 1;
                    continue;
                }
                Record::from_csv(h, &records::split(line))
            }
        };
        if let Some(rec) = record.filter(|r| keep(r)) {
            out.records.push(rec);
        }
    }
    out
}

fn header_line() -> &'static str {
    "record,at,probe,status,rtt_ms,reason,details"
}

/// Opens a log to append to. A CSV log gets the header first when it is new, or when it was
/// written before 8.0 and its columns differ.
pub fn open(path: &Path, format: Format) -> Result<std::fs::File, String> {
    let first = std::fs::File::open(path).ok().and_then(|f| {
        let mut l = String::new();
        std::io::BufReader::new(f).read_line(&mut l).ok()?;
        Some(l.trim_end().to_string())
    });
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if format == Format::Csv && first.as_deref().is_none_or(|l| l != header_line()) {
        writeln!(f, "{}", header()).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(f)
}

/// The target as its canonical Probe URL (spec `rules/probe.md`, Normalizing); a bare host
/// is measured as `kind`.
pub fn target_url(name: &str, kind: Kind) -> String {
    if let Ok(p) = name.parse::<model::Probe>() {
        return p.to_string();
    }
    // A query string the Probe URL can't take, such as `?y`, is kept as typed.
    if let Some(u) = probe::http::Url::parse(name) {
        let (scheme, default) = if u.tls { ("https", 443) } else { ("http", 80) };
        let port = if u.port == default {
            String::new()
        } else {
            format!(":{}", u.port)
        };
        return format!(
            "{scheme}://{}{port}{}",
            bracket(&u.host.to_lowercase()),
            u.path
        );
    }
    let host = bracket(&super::stats::host_of(name).to_lowercase());
    let text = match kind {
        Kind::Icmp => format!("icmp://{host}"),
        Kind::Tcp(port) => format!("tcp://{host}:{port}"),
        Kind::Dns => format!("dns://{host}"),
        Kind::Http => format!("http://{host}/"),
    };
    text.parse::<model::Probe>().map_or(text, |p| p.to_string())
}

fn bracket(host: &str) -> String {
    if host.contains(':') {
        format!("[{host}]")
    } else {
        host.to_string()
    }
}

/// What gets looked up for a name, and the DNS query a dns probe sends.
pub struct Context<'a> {
    pub dns_query: &'a str,
    /// A reverse DNS name for an address, if one has come back.
    pub rdns: &'a dyn Fn(IpAddr) -> Option<String>,
}

/// One round to one target as its record: a Result, or Skipped when nothing was sent. None
/// when it couldn't be sent for another reason, such as no ICMP on this system.
///
/// Beside the spec's `details`, Windows adds `address` and `rdns` (the target's), the DNS
/// query's `query`, `qtype`, `answers` and `truncated`, `timings.request_sent`, and each
/// hop's `rdns`, `reply_ttl` and `icmp_status`.
pub fn record(at_ms: u64, name: &str, kind: Kind, r: &Reply, cx: &Context) -> Option<Record> {
    let at = At::millis(at_ms);
    let probe = target_url(name, kind);
    let skipped = |reason: &str| Record::Skipped {
        at,
        probe: probe.clone(),
        reason: reason.into(),
    };
    if r.unresolved.is_some() {
        return Some(skipped("unresolved"));
    }
    if r.no_route.is_some() {
        return Some(skipped("no_route"));
    }
    if r.denied {
        return Some(skipped("denied"));
    }
    let addr = r.addr?;
    if r.error.is_some() {
        return None;
    }
    let mut d = Map::new();
    d.insert("address".into(), addr.to_string().into());
    if let Some(n) = (cx.rdns)(addr) {
        d.insert("rdns".into(), n.into());
    }
    let mut rtt = r.rtt_ms.map(micros);
    let mut failure = r.failure.clone();
    match &r.detail {
        Detail::None => {}
        Detail::Icmp {
            from,
            rtt_ms,
            status,
            reply_ttl,
        } => {
            if *from == addr {
                rtt = Some(micros(*rtt_ms));
                if let Some(t) = reply_ttl {
                    d.insert("reply_ttl".into(), (*t).into());
                }
            } else {
                // A router answered for the host, as unreachable: a failure.
                let s = probe::icmp_status(*status);
                d.insert("icmp_status".into(), s.clone().into());
                d.insert("responder".into(), from.to_string().into());
                failure = Some(s);
                rtt = None;
            }
        }
        Detail::Tcp { open } => {
            d.insert("state".into(), if *open { "open" } else { "closed" }.into());
        }
        Detail::Dns(a) => {
            d.insert("rcode".into(), rcode(a.rcode).into());
            d.insert("query".into(), cx.dns_query.into());
            d.insert("qtype".into(), "A".into());
            d.insert("answers".into(), a.answers.into());
            d.insert("truncated".into(), a.truncated.into());
        }
        Detail::Http(a) => {
            d.insert("http_status".into(), a.status.into());
            if let Some(v) = &a.version {
                d.insert("http_version".into(), v.clone().into());
            }
            if let Some(t) = a.timing {
                let ms = |d: Option<std::time::Duration>| {
                    d.map(|d| records::num(micros_f64(d.as_secs_f64() * 1000.0)))
                };
                let timings: Map<String, Value> = [
                    ("dns", ms(t.dns)),
                    ("connect", ms(t.connect)),
                    ("tls", ms(t.tls)),
                    ("first_byte", ms(t.first_byte)),
                    ("request_sent", ms(t.request_sent)),
                ]
                .into_iter()
                .filter_map(|(k, v)| Some((k.to_string(), v?)))
                .collect();
                d.insert("timings".into(), timings.into());
            }
        }
    }
    let hops = r.path.as_deref().map(trimmed).unwrap_or_default();
    if !hops.is_empty() {
        let hs: Vec<Value> = hops
            .iter()
            .enumerate()
            .map(|(i, h)| {
                let mut o = json!({"ttl": i + 1});
                if let Some(h) = h {
                    o["address"] = h.from.to_string().into();
                    if let Some(r) = h.rtt_ms {
                        o["rtt_ms"] = records::num(micros(r));
                    }
                    if let Some(n) = (cx.rdns)(h.from) {
                        o["rdns"] = n.into();
                    }
                    if let Some(t) = h.reply_ttl {
                        o["reply_ttl"] = t.into();
                    }
                    if let Some(s) = h.status {
                        o["icmp_status"] = probe::icmp_status(s).into();
                    }
                }
                o
            })
            .collect();
        d.insert("hops".into(), hs.into());
    }
    let answered = rtt.is_some() || (r.detail != Detail::None && failure.is_none());
    let (status, reason) = match failure {
        Some(f) => (Status::Failure, Some(f)),
        None if answered => (Status::Success, None),
        None => (Status::Failure, Some("timeout".to_string())),
    };
    Some(Record::Sent {
        at,
        probe,
        status,
        rtt_ms: rtt.filter(|_| status == Status::Success),
        reason,
        details: d,
    })
}

/// Milliseconds to the microsecond: f32 widened to f64 would otherwise print as 0.23730599880218506.
fn micros(ms: f32) -> f64 {
    micros_f64(f64::from(ms))
}

fn micros_f64(ms: f64) -> f64 {
    (ms * 1000.0).round() / 1000.0
}

/// RFC 1035 §4.1.1 and RFC 6895 §2.3 response code names.
fn rcode(code: u8) -> String {
    match code {
        0 => "NOERROR",
        1 => "FORMERR",
        2 => "SERVFAIL",
        3 => "NXDOMAIN",
        4 => "NOTIMP",
        5 => "REFUSED",
        _ => return format!("RCODE{code}"),
    }
    .into()
}

/// A path up to the TTL that reached the target, without the silence after the last answer.
fn trimmed(path: &[PathHop]) -> Vec<PathHop> {
    let reached = path
        .iter()
        .position(|h| h.is_some_and(|h| h.reached))
        .map_or(path.len(), |i| i + 1);
    let len = path[..reached]
        .iter()
        .rposition(Option::is_some)
        .map_or(0, |i| i + 1);
    path[..len].to_vec()
}

/// A logged target's rounds back as replies, oldest first, each with the epoch ms it was sent.
/// Only `target` (normalized) is read, from `since_ms` on.
pub fn replay(records: &[Record], target: &str, since_ms: u64) -> Vec<(u64, Reply)> {
    records
        .iter()
        .filter(|r| r.probe() == target && r.at().ms >= since_ms)
        .map(|r| {
            let reply = match r {
                Record::Skipped { reason, .. } => Reply {
                    denied: reason == "denied",
                    no_route: (reason == "no_route").then(|| "no route".into()),
                    unresolved: (reason != "denied" && reason != "no_route").then(String::new),
                    ..Default::default()
                },
                Record::Sent {
                    status,
                    rtt_ms,
                    reason,
                    details,
                    ..
                } => {
                    let addr: Option<IpAddr> = details
                        .get("address")
                        .and_then(Value::as_str)
                        .and_then(|a| a.parse().ok());
                    let path = details.get("hops").and_then(Value::as_array).map(|hs| {
                        let len = hs
                            .iter()
                            .filter_map(|h| h["ttl"].as_u64())
                            .max()
                            .unwrap_or(0);
                        let mut path: Vec<PathHop> = vec![None; len as usize];
                        for h in hs {
                            let from = h["address"].as_str().and_then(|a| a.parse().ok());
                            if let (Some(ttl @ 1..), Some(from)) = (h["ttl"].as_u64(), from) {
                                path[ttl as usize - 1] = Some(HopAnswer::new(
                                    from,
                                    h["rtt_ms"].as_f64().map(|v| v as f32),
                                    Some(from) == addr,
                                ));
                            }
                        }
                        path
                    });
                    // Silence, and a router's unreachable, are lost; any other failure says why.
                    let silent =
                        reason.as_deref() == Some("timeout") || details.contains_key("icmp_status");
                    Reply {
                        addr,
                        rtt_ms: rtt_ms
                            .filter(|_| *status == Status::Success)
                            .map(|v| v as f32),
                        failure: reason.clone().filter(|_| !silent),
                        path,
                        ..Default::default()
                    }
                }
            };
            (r.at().ms, reply)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: u64 = 1_764_770_401_250; // 2025-12-03T14:00:01.250Z

    fn cx() -> Context<'static> {
        Context {
            dns_query: "example.com",
            rdns: &|a: IpAddr| (a.to_string() == "192.168.1.1").then(|| "router.lan".into()),
        }
    }

    fn traced() -> Reply {
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        Reply {
            addr: Some(ip("93.184.215.14")),
            rtt_ms: Some(12.0),
            detail: Detail::Icmp {
                from: ip("93.184.215.14"),
                rtt_ms: 12.0,
                status: 0,
                reply_ttl: Some(56),
            },
            path: Some(vec![
                Some(HopAnswer {
                    status: Some(11013),
                    reply_ttl: Some(64),
                    ..HopAnswer::new(ip("192.168.1.1"), Some(1.0), false)
                }),
                None,
                Some(HopAnswer::new(ip("93.184.215.14"), Some(12.0), true)),
                Some(HopAnswer::new(ip("93.184.215.14"), Some(12.0), true)),
                None,
            ]),
            ..Default::default()
        }
    }

    fn rec(name: &str, k: Kind, r: &Reply) -> Record {
        record(AT, name, k, r, &cx()).unwrap()
    }

    #[test]
    fn targets_are_normalized_urls() {
        assert_eq!(target_url("Example.COM", Kind::Icmp), "icmp://example.com");
        assert_eq!(target_url("gateway", Kind::Icmp), "icmp://gateway");
        assert_eq!(
            target_url("example.com", Kind::Tcp(443)),
            "tcp://example.com:443"
        );
        assert_eq!(
            target_url("tcp://example.com:22", Kind::Tcp(22)),
            "tcp://example.com:22"
        );
        assert_eq!(target_url("dns://1.1.1.1:53", Kind::Dns), "dns://1.1.1.1");
        assert_eq!(
            target_url("https://Example.com", Kind::Http),
            "https://example.com/"
        );
        assert_eq!(
            target_url("http://h:8080/x?y", Kind::Http),
            "http://h:8080/x?y"
        );
        assert_eq!(
            target_url("2606:4700::1111", Kind::Icmp),
            "icmp://[2606:4700::1111]"
        );
    }

    #[test]
    fn a_traced_round_is_one_result_with_its_hops_to_the_target() {
        let r = rec("example.com", Kind::Icmp, &traced());
        assert_eq!(
            r.json().to_string(),
            concat!(
                r#"{"at":"2025-12-03T14:00:01.250Z","details":{"address":"93.184.215.14","#,
                r#""hops":[{"address":"192.168.1.1","icmp_status":"ttl_expired","rdns":"router.lan","reply_ttl":64,"rtt_ms":1,"ttl":1},"#,
                r#"{"ttl":2},{"address":"93.184.215.14","rtt_ms":12,"ttl":3}],"reply_ttl":56},"#,
                r#""probe":"icmp://example.com","record":"result","rtt_ms":12,"status":"success"}"#
            ),
            "TTLs 4 and 5 are past the target"
        );
        assert_eq!(micros(0.237_306), 0.237);
    }

    #[test]
    fn each_kind_writes_what_its_answer_said() {
        let ms = std::time::Duration::from_millis;
        let with = |detail| Reply {
            addr: Some("1.1.1.1".parse().unwrap()),
            rtt_ms: Some(5.0),
            detail,
            ..Default::default()
        };
        let details = |k, name, r: &Reply| rec(name, k, r).json()["details"].clone();
        let tcp = rec("1.1.1.1", Kind::Tcp(22), &with(Detail::Tcp { open: false })).json();
        assert_eq!(tcp["status"], "success", "a reset is an answer");
        assert_eq!(tcp["details"]["state"], "closed");
        let dns = details(
            Kind::Dns,
            "1.1.1.1",
            &with(Detail::Dns(probe::DnsAnswer {
                rtt: ms(5),
                rcode: 3,
                answers: 0,
                truncated: false,
            })),
        );
        assert_eq!(
            dns,
            json!({"address": "1.1.1.1", "rcode": "NXDOMAIN", "query": "example.com",
                   "qtype": "A", "answers": 0, "truncated": false})
        );
        let http = details(
            Kind::Http,
            "https://one.one.one.one/",
            &with(Detail::Http(probe::HttpAnswer {
                rtt: ms(5),
                status: 301,
                version: Some("1.1".into()),
                timing: Some(probe::HttpTiming {
                    dns: Some(ms(1)),
                    connect: Some(ms(2)),
                    tls: None,
                    request_sent: Some(std::time::Duration::from_micros(250)),
                    first_byte: Some(ms(3)),
                }),
            })),
        );
        assert_eq!(
            http,
            json!({"address": "1.1.1.1", "http_status": 301, "http_version": "1.1",
                   "timings": {"dns": 1, "connect": 2, "first_byte": 3, "request_sent": 0.25}})
        );
        let timeout = rec(
            "1.1.1.1",
            Kind::Tcp(443),
            &Reply {
                addr: Some("1.1.1.1".parse().unwrap()),
                ..Default::default()
            },
        );
        assert_eq!(
            timeout.json().to_string(),
            r#"{"at":"2025-12-03T14:00:01.250Z","details":{"address":"1.1.1.1"},"probe":"tcp://1.1.1.1:443","reason":"timeout","record":"result","status":"failure"}"#
        );
    }

    #[test]
    fn nothing_sent_is_skipped() {
        let r = Reply {
            unresolved: Some("no gateway".into()),
            ..Default::default()
        };
        assert_eq!(
            rec("gateway", Kind::Icmp, &r).json().to_string(),
            r#"{"at":"2025-12-03T14:00:01.250Z","probe":"icmp://gateway","reason":"unresolved","record":"skipped"}"#
        );
        let denied = Reply {
            addr: Some("1.1.1.1".parse().unwrap()),
            denied: true,
            ..Default::default()
        };
        assert_eq!(
            rec("1.1.1.1", Kind::Icmp, &denied).json()["reason"],
            "denied"
        );
        let no_icmp = Reply {
            addr: Some("1.1.1.1".parse().unwrap()),
            error: Some("no ICMP".into()),
            ..Default::default()
        };
        assert_eq!(record(AT, "1.1.1.1", Kind::Icmp, &no_icmp, &cx()), None);
    }

    #[test]
    fn both_formats_read_back_what_they_wrote_and_replay_the_round() {
        let rs = vec![
            rec("example.com", Kind::Icmp, &traced()),
            Record::Skipped {
                at: At::millis(AT + 1000),
                probe: "icmp://example.com".into(),
                reason: "unresolved".into(),
            },
        ];
        for format in [Format::Jsonl, Format::Csv] {
            let mut text = String::new();
            if format == Format::Csv {
                text += &(header() + "\n");
            }
            for r in &rs {
                text += &(line(r, format) + "\n");
            }
            text += "not a record\n";
            let back = read(text.as_bytes(), format, |_| true).records;
            assert_eq!(back, rs, "{format:?}");
            let replies = replay(&back, "icmp://example.com", AT);
            assert_eq!(replies.len(), 2);
            let (at, reply) = &replies[0];
            assert_eq!(*at, AT);
            assert_eq!(reply.rtt_ms, Some(12.0));
            let path = reply.path.as_ref().unwrap();
            assert_eq!(path.len(), 3);
            assert_eq!(path[1], None);
            assert!(path[2].unwrap().reached, "reached");
            assert!(replies[1].1.unresolved.is_some());
            assert_eq!(
                replay(&back, "icmp://example.com", AT + 1).len(),
                1,
                "older records stay out"
            );
            assert!(replay(&back, "icmp://other", 0).is_empty());
        }
    }

    #[test]
    fn a_routers_unreachable_is_a_failure_and_replays_as_lost() {
        let r = Reply {
            addr: Some("1.1.1.1".parse().unwrap()),
            detail: Detail::Icmp {
                from: "10.0.0.1".parse().unwrap(),
                rtt_ms: 4.0,
                status: 11003,
                reply_ttl: Some(254),
            },
            ..Default::default()
        };
        let j = rec("1.1.1.1", Kind::Icmp, &r).json();
        assert_eq!(j["status"], "failure");
        assert_eq!(j["reason"], "dest_host_unreachable");
        assert_eq!(j["details"]["icmp_status"], "dest_host_unreachable");
        assert_eq!(j["details"]["responder"], "10.0.0.1");
        let back = replay(&[rec("1.1.1.1", Kind::Icmp, &r)], "icmp://1.1.1.1", AT);
        assert_eq!((back[0].1.rtt_ms, back[0].1.failure.clone()), (None, None));
    }

    #[test]
    fn a_tls_failure_says_why_and_replays_as_loss() {
        let r = Reply {
            addr: Some("1.1.1.1".parse().unwrap()),
            failure: Some("TLS handshake or certificate check failed".into()),
            ..Default::default()
        };
        let rs = [rec("https://1.1.1.1/", Kind::Http, &r)];
        assert_eq!(
            rs[0].json()["reason"],
            "TLS handshake or certificate check failed"
        );
        let back = replay(&rs, "https://1.1.1.1/", 0);
        assert_eq!(back[0].1.rtt_ms, None);
        assert_eq!(back[0].1.failure, r.failure);
    }

    #[test]
    fn a_hop_at_ttl_zero_is_skipped_not_a_panic() {
        let text = r#"{"record":"result","at":"2025-12-03T14:00:01.250Z","probe":"icmp://1.1.1.1","status":"success","rtt_ms":9,"details":{"address":"1.1.1.1","hops":[{"ttl":0,"address":"10.0.0.1"}]}}"#;
        let rs = read(text.as_bytes(), Format::Jsonl, |_| true).records;
        let replies = replay(&rs, "icmp://1.1.1.1", 0);
        assert_eq!(replies[0].1.path.as_deref(), Some(&[][..]));
    }

    #[test]
    fn reading_skips_bad_lines_counts_old_ones_and_holds_only_what_is_kept() {
        let ok = |at: &str| {
            format!(
                r#"{{"record":"skipped","at":"{at}","probe":"icmp://gateway","reason":"unresolved"}}"#
            )
        };
        let mut text = ok("2025-12-03T14:00:00.000Z").into_bytes();
        text.extend_from_slice(b"\n{\"record\":\"\xff\xfe\"}\n");
        text.extend_from_slice(br#"{"type":"unresolved","at":"2025-12-03T14:00:00.500Z","target":"icmp://gateway","reason":"x"}"#);
        text.push(b'\n');
        text.extend_from_slice(ok("2025-12-03T14:00:01.000Z").as_bytes());
        text.push(b'\n');
        text.extend_from_slice(ok("2025-12-03T14:00:02.000Z").as_bytes());
        let all = read(&text[..], Format::Jsonl, |_| true);
        assert_eq!(
            all.records.len(),
            3,
            "the line that isn't UTF-8 doesn't end the read"
        );
        assert_eq!(all.old_lines, 1);
        let late = read(&text[..], Format::Jsonl, |r| r.at().ms > 1_764_770_400_500);
        assert_eq!(late.records.len(), 2);
    }

    #[test]
    fn a_csv_log_from_before_8_0_is_skipped_up_to_the_new_header() {
        let r = Record::Skipped {
            at: At::millis(AT),
            probe: "icmp://gateway".into(),
            reason: "unresolved".into(),
        };
        let text = format!(
            "type,at,target,reason\nunresolved,2025-12-03T14:00:00.000Z,icmp://gateway,x\n{}\n{}\n",
            header(),
            line(&r, Format::Csv)
        );
        let back = read(text.as_bytes(), Format::Csv, |_| true);
        assert_eq!((back.records, back.old_lines), (vec![r], 1));
    }

    #[test]
    fn the_header_is_the_specs() {
        assert_eq!(header_line(), header());
    }

    #[test]
    fn the_format_comes_from_the_flag_or_the_extension() {
        let p = Path::new;
        assert_eq!(Format::of(p("a.CSV"), None), Ok(Format::Csv));
        assert_eq!(Format::of(p("a.ndjson"), None), Ok(Format::Jsonl));
        assert_eq!(Format::of(p("a.log"), Some(Format::Csv)), Ok(Format::Csv));
        assert!(Format::of(p("a.log"), None).is_err());
    }
}
