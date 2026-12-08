//! The probe log: a record per reply, per traced hop and per unresolved target, as JSON Lines
//! or CSV (ADR 0032).

use super::stats::{Detail, HopAnswer, Kind, PathHop, Reply};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::HashMap,
    io::{BufRead, Write},
    net::IpAddr,
    path::Path,
};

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

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Timing {
    pub dns_ms: Option<f64>,
    pub connect_ms: Option<f64>,
    pub tls_ms: Option<f64>,
    pub request_sent_ms: Option<f64>,
    pub first_byte_ms: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tls {
    pub version: String,
    pub cipher: String,
}

/// Every field of every record type; which ones a record has depends on its `type` and `kind`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Record {
    #[serde(rename = "type")]
    pub ty: String,
    pub at: String,
    pub target: String,
    pub kind: Option<String>,
    pub target_ip: Option<String>,
    pub target_rdns: Option<String>,
    pub port: Option<u16>,
    pub result: Option<String>,
    pub rtt_ms: Option<f64>,
    pub trace_id: Option<String>,
    pub ttl: Option<u8>,
    pub responder_ip: Option<String>,
    pub responder_rdns: Option<String>,
    pub reply_ttl: Option<u8>,
    /// A string for icmp, tcp and trace; the HTTP status code for http.
    pub status: Option<Value>,
    pub query: Option<String>,
    pub qtype: Option<String>,
    pub rcode: Option<String>,
    pub answers: Option<u32>,
    pub truncated: Option<bool>,
    pub http_version: Option<String>,
    pub timing: Option<Timing>,
    pub tls: Option<Tls>,
    pub reason: Option<String>,
}

/// The CSV columns: every field, with `timing` and `tls` flattened.
pub const COLUMNS: [&str; 29] = [
    "type",
    "at",
    "target",
    "kind",
    "target_ip",
    "target_rdns",
    "port",
    "result",
    "rtt_ms",
    "trace_id",
    "ttl",
    "responder_ip",
    "responder_rdns",
    "reply_ttl",
    "status",
    "query",
    "qtype",
    "rcode",
    "answers",
    "truncated",
    "http_version",
    "timing_dns_ms",
    "timing_connect_ms",
    "timing_tls_ms",
    "timing_request_sent_ms",
    "timing_first_byte_ms",
    "tls_version",
    "tls_cipher",
    "reason",
];

impl Record {
    /// The fields this record's type and kind have, in the order they're written.
    fn fields(&self) -> &'static [&'static str] {
        if self.ty == "unresolved" {
            return &["type", "at", "target", "reason"];
        }
        match self.kind.as_deref() {
            Some("icmp") => &[
                "type",
                "at",
                "target",
                "kind",
                "target_ip",
                "target_rdns",
                "result",
                "rtt_ms",
                "trace_id",
                "responder_ip",
                "reply_ttl",
                "status",
            ],
            Some("tcp") => &[
                "type",
                "at",
                "target",
                "kind",
                "target_ip",
                "target_rdns",
                "port",
                "result",
                "rtt_ms",
                "trace_id",
                "status",
            ],
            Some("dns") => &[
                "type",
                "at",
                "target",
                "kind",
                "target_ip",
                "target_rdns",
                "port",
                "result",
                "rtt_ms",
                "trace_id",
                "query",
                "qtype",
                "rcode",
                "answers",
                "truncated",
            ],
            Some("http") => &[
                "type",
                "at",
                "target",
                "kind",
                "target_ip",
                "target_rdns",
                "port",
                "result",
                "rtt_ms",
                "trace_id",
                "status",
                "http_version",
                "timing",
                "tls",
                "reason",
            ],
            _ => &[
                "type",
                "at",
                "target",
                "kind",
                "target_ip",
                "target_rdns",
                "result",
                "rtt_ms",
                "trace_id",
                "ttl",
                "responder_ip",
                "responder_rdns",
                "reply_ttl",
                "status",
            ],
        }
    }

    pub fn jsonl(&self) -> String {
        let Value::Object(all) = serde_json::to_value(self).unwrap_or_default() else {
            return String::new();
        };
        let parts: Vec<String> = self
            .fields()
            .iter()
            // A reply's trace_id and an http reply's tls are left out when there is none.
            .filter(|k| !(matches!(**k, "trace_id" | "tls") && all[**k].is_null()))
            .map(|k| {
                // Straight from the struct, so the nested fields keep their order.
                let v = match *k {
                    "timing" => serde_json::to_string(&self.timing).unwrap_or_default(),
                    "tls" => serde_json::to_string(&self.tls).unwrap_or_default(),
                    _ => all[*k].to_string(),
                };
                format!("{}:{v}", Value::from(*k))
            })
            .collect();
        format!("{{{}}}", parts.join(","))
    }

    pub fn csv(&self) -> String {
        let all = serde_json::to_value(self).unwrap_or_default();
        COLUMNS
            .iter()
            .map(|c| {
                let v = match c.split_once('_') {
                    Some((group @ ("timing" | "tls"), field)) => &all[group][field],
                    _ => &all[*c],
                };
                match v {
                    Value::Null => String::new(),
                    Value::String(s) => csv_field(s),
                    v => v.to_string(),
                }
            })
            .collect::<Vec<_>>()
            .join(",")
    }

    pub fn line(&self, format: Format) -> String {
        match format {
            Format::Csv => self.csv(),
            Format::Jsonl => self.jsonl(),
        }
    }
}

fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// One CSV line's fields, unquoting as RFC 4180 does. Fields never hold newlines here.
fn csv_split(line: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, quoted) {
            ('"', true) if chars.peek() == Some(&'"') => {
                chars.next();
                out.last_mut().unwrap().push('"');
            }
            ('"', _) => quoted = !quoted,
            (',', false) => out.push(String::new()),
            (c, _) => out.last_mut().unwrap().push(c),
        }
    }
    out
}

/// A CSV row back into a record, by the header's column names.
fn from_csv(header: &[String], row: &[String]) -> Option<Record> {
    let mut obj = serde_json::Map::new();
    let mut nested: HashMap<&str, serde_json::Map<String, Value>> = HashMap::new();
    for (name, cell) in header.iter().zip(row) {
        if cell.is_empty() {
            continue;
        }
        let v = match name.as_str() {
            "port" | "ttl" | "reply_ttl" | "answers" | "rtt_ms" => {
                Value::from(cell.parse::<f64>().ok()?)
            }
            n if n.starts_with("timing_") => Value::from(cell.parse::<f64>().ok()?),
            "truncated" => Value::from(cell == "true"),
            "status" => cell
                .parse::<u64>()
                .map_or_else(|_| Value::from(cell.as_str()), Value::from),
            _ => Value::from(cell.as_str()),
        };
        match name.split_once('_') {
            Some((group @ ("timing" | "tls"), field)) => {
                nested.entry(group).or_default().insert(field.into(), v);
            }
            _ => {
                obj.insert(name.clone(), v);
            }
        }
    }
    for (group, m) in nested {
        obj.insert(group.into(), Value::Object(m));
    }
    // Integers parsed as floats above; serde won't take 443.0 as a u16.
    for k in ["port", "ttl", "reply_ttl", "answers"] {
        if let Some(n) = obj.get(k).and_then(Value::as_f64) {
            obj.insert(k.into(), Value::from(n as u64));
        }
    }
    serde_json::from_value(Value::Object(obj)).ok()
}

/// The records in a log that `keep` admits, one line at a time so only those are held.
/// Lines that aren't a record, or aren't UTF-8, are skipped.
pub fn read(mut r: impl BufRead, format: Format, keep: impl Fn(&Record) -> bool) -> Vec<Record> {
    let mut header: Option<Vec<String>> = None;
    let mut out = Vec::new();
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
            Format::Jsonl => serde_json::from_str::<Record>(line).ok(),
            Format::Csv => match &header {
                None => {
                    header = Some(csv_split(line));
                    continue;
                }
                Some(h) => from_csv(h, &csv_split(line)),
            },
        };
        if let Some(rec) = record.filter(|r| {
            matches!(r.ty.as_str(), "reply" | "unresolved") && parse_utc_ms(&r.at).is_some()
        }) && keep(&rec)
        {
            out.push(rec);
        }
    }
    out
}

/// Opens a log to append to, writing the CSV header if the file is new or empty.
pub fn open(path: &Path, format: Format) -> Result<std::fs::File, String> {
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let empty = f.metadata().map(|m| m.len() == 0).unwrap_or(true);
    if empty && format == Format::Csv {
        writeln!(f, "{}", COLUMNS.join(",")).map_err(|e| format!("{}: {e}", path.display()))?;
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

fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Icmp => "icmp",
        Kind::Tcp(_) => "tcp",
        Kind::Dns => "dns",
        Kind::Http => "http",
    }
}

/// What gets looked up for a name, and the DNS query a dns probe sends.
pub struct Context<'a> {
    pub dns_query: &'a str,
    /// A reverse DNS name for an address, if one has come back.
    pub rdns: &'a dyn Fn(IpAddr) -> Option<String>,
}

/// One round to one target as records: its reply then each traced hop, or one `unresolved`.
/// `new_id` names the trace.
pub fn records(
    at_ms: u64,
    name: &str,
    kind: Kind,
    r: &Reply,
    cx: &Context,
    new_id: impl FnOnce() -> String,
) -> Vec<Record> {
    let at = utc_ms(at_ms);
    let target = target_url(name, kind);
    if let Some(reason) = &r.unresolved {
        return vec![Record {
            ty: "unresolved".into(),
            at,
            target,
            reason: Some(reason.clone()),
            ..Default::default()
        }];
    }
    let Some(addr) = r.addr else {
        return Vec::new(); // Nothing was sent, such as no ICMP on this system.
    };
    if r.error.is_some() && !r.denied {
        return Vec::new();
    }
    let hops = r.path.as_deref().map(trimmed).unwrap_or_default();
    let trace_id = (!hops.is_empty()).then(new_id);
    let base = Record {
        ty: "reply".into(),
        at,
        target,
        target_ip: Some(addr.to_string()),
        target_rdns: (cx.rdns)(addr),
        trace_id: trace_id.clone(),
        ..Default::default()
    };
    let port = match kind {
        Kind::Tcp(p) => Some(p),
        Kind::Dns => Some(53),
        Kind::Http => probe::http::Url::parse(name).map(|u| u.port),
        Kind::Icmp => None,
    };
    let mut reply = Record {
        kind: Some(kind_name(kind).into()),
        port,
        result: Some(
            if r.denied {
                "denied"
            } else if r.failure.is_some() {
                "failed"
            } else if r.rtt_ms.is_some() || r.detail != Detail::None {
                "answered"
            } else {
                "timeout"
            }
            .into(),
        ),
        rtt_ms: r.rtt_ms.map(micros),
        reason: r.failure.clone(),
        ..base.clone()
    };
    if kind == Kind::Dns {
        reply.query = Some(cx.dns_query.into());
        reply.qtype = Some("A".into());
    }
    match &r.detail {
        Detail::None => {}
        Detail::Icmp {
            from,
            rtt_ms,
            status,
            reply_ttl,
        } => {
            reply.rtt_ms = Some(micros(*rtt_ms));
            reply.responder_ip = Some(from.to_string());
            reply.reply_ttl = *reply_ttl;
            reply.status = Some(probe::icmp_status(*status).into());
        }
        Detail::Tcp { open } => {
            reply.status = Some(if *open { "open" } else { "closed" }.into());
        }
        Detail::Dns(a) => {
            reply.rcode = Some(rcode(a.rcode));
            reply.answers = Some(a.answers.into());
            reply.truncated = Some(a.truncated);
        }
        Detail::Http(a) => {
            reply.status = Some(a.status.into());
            reply.http_version.clone_from(&a.version);
            let d =
                |d: Option<std::time::Duration>| d.map(|d| micros_f64(d.as_secs_f64() * 1000.0));
            reply.timing = a.timing.map(|t| Timing {
                dns_ms: d(t.dns),
                connect_ms: d(t.connect),
                tls_ms: d(t.tls),
                request_sent_ms: d(t.request_sent),
                first_byte_ms: d(t.first_byte),
            });
        }
    }
    let mut out = vec![reply];
    for (i, hop) in hops.iter().enumerate() {
        out.push(Record {
            kind: Some("trace".into()),
            ttl: Some(i as u8 + 1),
            result: Some(if hop.is_some() { "answered" } else { "timeout" }.into()),
            rtt_ms: hop.and_then(|h| h.rtt_ms).map(micros),
            responder_ip: hop.map(|h| h.from.to_string()),
            responder_rdns: hop.and_then(|h| (cx.rdns)(h.from)),
            reply_ttl: hop.and_then(|h| h.reply_ttl),
            status: hop
                .and_then(|h| h.status)
                .map(|s| probe::icmp_status(s).into()),
            ..base.clone()
        });
    }
    out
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
    let mut hops: HashMap<&str, Vec<&Record>> = HashMap::new();
    for r in records
        .iter()
        .filter(|r| r.kind.as_deref() == Some("trace"))
    {
        if let Some(id) = r.trace_id.as_deref() {
            hops.entry(id).or_default().push(r);
        }
    }
    records
        .iter()
        .filter(|r| r.target == target && r.kind.as_deref() != Some("trace"))
        .filter_map(|r| Some((parse_utc_ms(&r.at).filter(|t| *t >= since_ms)?, r)))
        .map(|(at, r)| {
            if r.ty == "unresolved" {
                return (
                    at,
                    Reply {
                        unresolved: r.reason.clone().or(Some(String::new())),
                        ..Default::default()
                    },
                );
            }
            let addr: Option<IpAddr> = r.target_ip.as_deref().and_then(|a| a.parse().ok());
            // A router's unreachable answered, but the host didn't: the live graph counts it lost.
            let reached = r.kind.as_deref() != Some("icmp")
                || r.responder_ip.is_none()
                || r.responder_ip == r.target_ip;
            let path = r.trace_id.as_deref().and_then(|id| hops.get(id)).map(|hs| {
                let len = hs.iter().filter_map(|h| h.ttl).max().unwrap_or(0) as usize;
                let mut path: Vec<PathHop> = vec![None; len];
                for h in hs {
                    let from = h.responder_ip.as_deref().and_then(|a| a.parse().ok());
                    if let (Some(ttl @ 1..), Some(from)) = (h.ttl, from) {
                        path[ttl as usize - 1] = Some(HopAnswer::new(
                            from,
                            h.rtt_ms.map(|v| v as f32),
                            Some(from) == addr,
                        ));
                    }
                }
                path
            });
            (
                at,
                Reply {
                    addr,
                    rtt_ms: r.rtt_ms.filter(|_| reached).map(|v| v as f32),
                    denied: r.result.as_deref() == Some("denied"),
                    failure: r
                        .reason
                        .clone()
                        .filter(|_| r.result.as_deref() == Some("failed")),
                    path,
                    ..Default::default()
                },
            )
        })
        .collect()
}

/// `2026-12-03T14:00:01.250Z`, from Howard Hinnant's days-to-civil algorithm
/// (https://howardhinnant.github.io/date_algorithms.html).
fn utc_ms(ms: u64) -> String {
    let secs = ms / 1000;
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60,
        ms % 1000
    )
}

/// The inverse of [`utc_ms`]; fractional seconds are optional.
pub fn parse_utc_ms(s: &str) -> Option<u64> {
    let s = s.strip_suffix('Z')?;
    let (date, time) = s.split_once('T')?;
    let mut d = date.split('-').map(|p| p.parse::<i64>().ok());
    let (y, m, day) = (d.next()??, d.next()??, d.next()??);
    let (hms, frac) = time.split_once('.').unwrap_or((time, "0"));
    let mut t = hms.split(':').map(|p| p.parse::<i64>().ok());
    let (h, min, sec) = (t.next()??, t.next()??, t.next()??);
    let ms: i64 = format!("{frac:0<3}")[..3].parse().ok()?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&day) {
        return None;
    }
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    u64::try_from(((days * 86_400 + h * 3600 + min * 60 + sec) * 1000) + ms).ok()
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

    #[test]
    fn times_are_utc_with_milliseconds_and_read_back() {
        assert_eq!(utc_ms(AT), "2025-12-03T14:00:01.250Z");
        assert_eq!(parse_utc_ms("2025-12-03T14:00:01.250Z"), Some(AT));
        assert_eq!(parse_utc_ms("2025-12-03T14:00:01Z"), Some(AT - 250));
        assert_eq!(parse_utc_ms("yesterday"), None);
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
    fn a_traced_round_is_a_reply_then_its_hops_to_the_target() {
        let rs = records(AT, "example.com", Kind::Icmp, &traced(), &cx(), || {
            "id".into()
        });
        assert_eq!(
            rs.len(),
            4,
            "the reply, then TTLs 1 to 3; 4 and 5 are past the target"
        );
        assert_eq!(
            rs[0].jsonl(),
            r#"{"type":"reply","at":"2025-12-03T14:00:01.250Z","target":"icmp://example.com","kind":"icmp","target_ip":"93.184.215.14","target_rdns":null,"result":"answered","rtt_ms":12.0,"trace_id":"id","responder_ip":"93.184.215.14","reply_ttl":56,"status":"echo_reply"}"#
        );
        assert_eq!(
            rs[1].jsonl(),
            r#"{"type":"reply","at":"2025-12-03T14:00:01.250Z","target":"icmp://example.com","kind":"trace","target_ip":"93.184.215.14","target_rdns":null,"result":"answered","rtt_ms":1.0,"trace_id":"id","ttl":1,"responder_ip":"192.168.1.1","responder_rdns":"router.lan","reply_ttl":64,"status":"ttl_expired"}"#
        );
        assert_eq!(rs[2].result.as_deref(), Some("timeout"));
        assert_eq!(micros(0.237_306), 0.237);
        assert_eq!(
            rs[3].responder_ip, rs[3].target_ip,
            "the last hop reached it"
        );
    }

    #[test]
    fn each_kind_writes_its_own_fields() {
        let r = Reply {
            addr: Some("1.1.1.1".parse().unwrap()),
            ..Default::default()
        };
        let line = |k, name| records(AT, name, k, &r, &cx(), || "id".into())[0].jsonl();
        assert!(
            line(Kind::Tcp(443), "1.1.1.1")
                .contains(r#""port":443,"result":"timeout","rtt_ms":null,"status":null}"#)
        );
        assert!(line(Kind::Dns, "1.1.1.1").contains(
            r#""query":"example.com","qtype":"A","rcode":null,"answers":null,"truncated":null}"#
        ));
        let http = line(Kind::Http, "https://one.one.one.one/");
        assert!(http.contains(r#""port":443"#), "{http}");
        assert!(
            http.ends_with(r#""status":null,"http_version":null,"timing":null,"reason":null}"#),
            "{http}"
        );
        let denied = Reply {
            denied: true,
            ..r.clone()
        };
        let rs = records(AT, "1.1.1.1", Kind::Icmp, &denied, &cx(), || "id".into());
        assert_eq!(rs[0].result.as_deref(), Some("denied"));
        assert_eq!(rs[0].trace_id, None, "no trace, so no id");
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
        let line = |k, name, r: &Reply| records(AT, name, k, r, &cx(), || "id".into())[0].jsonl();
        let tcp = line(Kind::Tcp(22), "1.1.1.1", &with(Detail::Tcp { open: false }));
        assert!(
            tcp.ends_with(r#""result":"answered","rtt_ms":5.0,"status":"closed"}"#),
            "{tcp}"
        );
        let dns = line(
            Kind::Dns,
            "1.1.1.1",
            &with(Detail::Dns(probe::DnsAnswer {
                rtt: ms(5),
                rcode: 3,
                answers: 0,
                truncated: false,
            })),
        );
        assert!(
            dns.ends_with(r#""rcode":"NXDOMAIN","answers":0,"truncated":false}"#),
            "{dns}"
        );
        let http = line(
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
        assert!(
            http.ends_with(r#""status":301,"http_version":"1.1","timing":{"dns_ms":1.0,"connect_ms":2.0,"tls_ms":null,"request_sent_ms":0.25,"first_byte_ms":3.0},"reason":null}"#),
            "{http}"
        );
        // A router's unreachable is an answer, though the host's round trip is lost.
        let unreachable = Reply {
            rtt_ms: None,
            ..with(Detail::Icmp {
                from: "10.0.0.1".parse().unwrap(),
                rtt_ms: 4.0,
                status: 11003,
                reply_ttl: Some(254),
            })
        };
        let icmp = line(Kind::Icmp, "1.1.1.1", &unreachable);
        assert!(icmp.ends_with(r#""result":"answered","rtt_ms":4.0,"responder_ip":"10.0.0.1","reply_ttl":254,"status":"dest_host_unreachable"}"#), "{icmp}");
        let csv = records(
            AT,
            "https://one.one.one.one/",
            Kind::Http,
            &with(Detail::Http(probe::HttpAnswer {
                rtt: ms(5),
                status: 200,
                version: None,
                timing: Some(probe::HttpTiming {
                    dns: Some(ms(1)),
                    ..Default::default()
                }),
            })),
            &cx(),
            || "id".into(),
        );
        let text = format!("{}\n{}\n", COLUMNS.join(","), csv[0].csv());
        assert_eq!(
            read(text.as_bytes(), Format::Csv, |_| true),
            csv,
            "nested timing round-trips through CSV"
        );
    }

    #[test]
    fn an_unresolved_target_is_its_own_record() {
        let r = Reply {
            unresolved: Some("no gateway".into()),
            ..Default::default()
        };
        let rs = records(AT, "gateway", Kind::Icmp, &r, &cx(), || unreachable!());
        assert_eq!(
            rs[0].jsonl(),
            r#"{"type":"unresolved","at":"2025-12-03T14:00:01.250Z","target":"icmp://gateway","reason":"no gateway"}"#
        );
    }

    #[test]
    fn both_formats_read_back_what_they_wrote_and_replay_the_round() {
        let mut rs = records(AT, "example.com", Kind::Icmp, &traced(), &cx(), || {
            "id".into()
        });
        rs.push(Record {
            ty: "unresolved".into(),
            at: utc_ms(AT + 1000),
            target: "icmp://example.com".into(),
            reason: Some("NXDOMAIN, \"gone\"".into()),
            ..Default::default()
        });
        for format in [Format::Jsonl, Format::Csv] {
            let mut text = String::new();
            if format == Format::Csv {
                text += &(COLUMNS.join(",") + "\n");
            }
            for r in &rs {
                text += &(r.line(format) + "\n");
            }
            text += "not a record\n";
            let back = read(text.as_bytes(), format, |_| true);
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
            assert!(
                replay(&back, "icmp://example.com", AT + 1).len() == 1,
                "older records stay out"
            );
            assert!(replay(&back, "icmp://other", 0).is_empty());
        }
    }

    #[test]
    fn a_routers_unreachable_replays_as_lost() {
        let r = Reply {
            addr: Some("1.1.1.1".parse().unwrap()),
            rtt_ms: None,
            detail: Detail::Icmp {
                from: "10.0.0.1".parse().unwrap(),
                rtt_ms: 4.0,
                status: 11003,
                reply_ttl: Some(254),
            },
            ..Default::default()
        };
        let rs = records(AT, "1.1.1.1", Kind::Icmp, &r, &cx(), || "id".into());
        assert_eq!(rs[0].rtt_ms, Some(4.0), "the log keeps the router's answer");
        let replies = replay(&rs, "icmp://1.1.1.1", AT);
        assert_eq!(replies[0].1.rtt_ms, None, "but the graph counts it lost");
        let echo = Reply {
            detail: Detail::Icmp {
                from: "1.1.1.1".parse().unwrap(),
                rtt_ms: 9.0,
                status: 0,
                reply_ttl: Some(58),
            },
            rtt_ms: Some(9.0),
            ..r
        };
        let rs = records(AT, "1.1.1.1", Kind::Icmp, &echo, &cx(), || "id".into());
        assert_eq!(replay(&rs, "icmp://1.1.1.1", AT)[0].1.rtt_ms, Some(9.0));
    }

    #[test]
    fn a_hop_at_ttl_zero_is_skipped_not_a_panic() {
        let text = concat!(
            r#"{"type":"reply","at":"2025-12-03T14:00:01.250Z","target":"icmp://1.1.1.1","kind":"icmp","target_ip":"1.1.1.1","result":"answered","rtt_ms":9.0,"trace_id":"x"}"#,
            "\n",
            r#"{"type":"reply","at":"2025-12-03T14:00:01.250Z","target":"icmp://1.1.1.1","kind":"trace","trace_id":"x","ttl":0,"responder_ip":"10.0.0.1"}"#,
            "\n",
        );
        let rs = read(text.as_bytes(), Format::Jsonl, |_| true);
        assert_eq!(rs.len(), 2);
        let replies = replay(&rs, "icmp://1.1.1.1", 0);
        assert_eq!(replies[0].1.path.as_deref(), Some(&[][..]));
    }

    #[test]
    fn reading_skips_bad_lines_and_holds_only_what_is_kept() {
        let ok = |at: &str| {
            format!(r#"{{"type":"unresolved","at":"{at}","target":"icmp://gateway","reason":"x"}}"#)
        };
        let mut text = ok("2025-12-03T14:00:00.000Z").into_bytes();
        text.extend_from_slice(b"\n{\"type\":\"\xff\xfe\"}\n");
        text.extend_from_slice(ok("2025-12-03T14:00:01.000Z").as_bytes());
        text.push(b'\n');
        text.extend_from_slice(ok("2025-12-03T14:00:02.000Z").as_bytes());
        let all = read(&text[..], Format::Jsonl, |_| true);
        assert_eq!(
            all.len(),
            3,
            "the line that isn't UTF-8 doesn't end the read"
        );
        let late = read(&text[..], Format::Jsonl, |r| {
            r.at.as_str() > "2025-12-03T14:00:00.5"
        });
        assert_eq!(late.len(), 2);
    }

    #[test]
    fn the_format_comes_from_the_flag_or_the_extension() {
        let p = Path::new;
        assert_eq!(Format::of(p("a.CSV"), None), Ok(Format::Csv));
        assert_eq!(Format::of(p("a.ndjson"), None), Ok(Format::Jsonl));
        assert_eq!(Format::of(p("a.log"), Some(Format::Csv)), Ok(Format::Csv));
        assert!(Format::of(p("a.log"), None).is_err());
    }

    #[test]
    fn a_tls_failure_is_a_failed_reply_with_its_reason_and_replays_as_loss() {
        let r = Reply {
            addr: Some("1.1.1.1".parse().unwrap()),
            failure: Some("TLS handshake or certificate check failed".into()),
            ..Default::default()
        };
        let rs = records(AT, "https://1.1.1.1/", Kind::Http, &r, &cx(), || {
            "id".into()
        });
        assert_eq!(rs[0].result.as_deref(), Some("failed"));
        assert_eq!(rs[0].reason.as_deref(), r.failure.as_deref());
        let back = replay(&rs, "https://1.1.1.1/", 0);
        assert_eq!(back[0].1.rtt_ms, None);
        assert_eq!(back[0].1.failure, r.failure);
    }
}
