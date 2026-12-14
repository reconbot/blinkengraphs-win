//! What blinkengraphs writes for people's scripts: Result, Skipped, Verdict and Export Row
//! records, as JSON Lines or CSV (spec `rules/records.md`).

use serde_json::{Map, Value};

/// The CSV columns of Result and Skipped records.
pub const RESULT_COLUMNS: [&str; 7] = [
    "record", "at", "probe", "status", "rtt_ms", "reason", "details",
];

/// The CSV columns of Export Rows.
pub const ROW_COLUMNS: [&str; 17] = [
    "record",
    "key",
    "interface",
    "gateway",
    "archive",
    "start",
    "step_s",
    "n",
    "lost",
    "sum",
    "min",
    "max",
    "loss",
    "avg",
    "p50",
    "p95",
    "p99",
];

/// A moment as records write it: Unix milliseconds, written to the second unless `fine`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct At {
    pub ms: u64,
    pub fine: bool,
}

impl At {
    pub fn secs(s: u64) -> At {
        At {
            ms: s * 1000,
            fine: false,
        }
    }

    pub fn millis(ms: u64) -> At {
        At { ms, fine: true }
    }

    /// RFC 3339 UTC; whole seconds, or milliseconds when `fine`.
    pub fn rfc3339(self) -> String {
        let secs = self.ms / 1000;
        let (y, m, d) = civil((secs / 86_400) as i64);
        let rem = secs % 86_400;
        let hms = format!("{:02}:{:02}:{:02}", rem / 3600, rem % 3600 / 60, rem % 60);
        if self.fine {
            format!("{y:04}-{m:02}-{d:02}T{hms}.{:03}Z", self.ms % 1000)
        } else {
            format!("{y:04}-{m:02}-{d:02}T{hms}Z")
        }
    }

    /// Reads `YYYY-MM-DDTHH:MM:SS[.fff]Z`, the shape records write.
    pub fn parse(s: &str) -> Option<At> {
        let s = s.strip_suffix('Z')?;
        let (date, time) = s.split_once('T')?;
        let num = |t: &str| t.parse::<i64>().ok();
        let mut dp = date.splitn(3, '-');
        let (y, mo, d) = (num(dp.next()?)?, num(dp.next()?)?, num(dp.next()?)?);
        let (hms, frac) = match time.split_once('.') {
            Some((h, f)) => (h, Some(f)),
            None => (time, None),
        };
        let mut tp = hms.splitn(3, ':');
        let (h, mi, sec) = (num(tp.next()?)?, num(tp.next()?)?, num(tp.next()?)?);
        let ms = match frac {
            Some(f) if !f.is_empty() && f.len() <= 3 && f.bytes().all(|b| b.is_ascii_digit()) => {
                num(&format!("{f:0<3}"))?
            }
            Some(_) => return None,
            None => 0,
        };
        let secs = days_from_civil(y, mo, d) * 86_400 + h * 3600 + mi * 60 + sec;
        Some(At {
            ms: u64::try_from(secs * 1000 + ms).ok()?,
            fine: frac.is_some(),
        })
    }
}

/// Days since 1970-01-01 to (year, month, day), Howard Hinnant's algorithm
/// (https://howardhinnant.github.io/date_algorithms.html).
fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = y - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// A number as records write it: whole numbers without a fraction.
pub fn num(v: f64) -> Value {
    if v.fract() == 0.0 && v.abs() < 9.0e15 {
        Value::from(v as i64)
    } else {
        serde_json::Number::from_f64(v).map_or(Value::Null, Value::Number)
    }
}

/// `v` with every whole float written as an integer, so JSON compares as records write it.
pub fn normalized(v: &Value) -> Value {
    match v {
        Value::Number(n) => n
            .as_f64()
            .map_or(v.clone(), |f| if n.is_f64() { num(f) } else { v.clone() }),
        Value::Array(a) => a.iter().map(normalized).collect(),
        Value::Object(o) => o.iter().map(|(k, v)| (k.clone(), normalized(v))).collect(),
        _ => v.clone(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Success,
    Failure,
}

/// One Probe's Round, or the Round it skipped.
#[derive(Clone, Debug, PartialEq)]
pub enum Result {
    Sent {
        at: At,
        probe: String,
        status: Status,
        rtt_ms: Option<f64>,
        reason: Option<String>,
        details: Map<String, Value>,
    },
    /// Nothing was sent: `denied`, `unresolved` or `no_route`.
    Skipped {
        at: At,
        probe: String,
        reason: String,
    },
}

impl Result {
    pub fn at(&self) -> At {
        match self {
            Result::Sent { at, .. } | Result::Skipped { at, .. } => *at,
        }
    }

    pub fn probe(&self) -> &str {
        match self {
            Result::Sent { probe, .. } | Result::Skipped { probe, .. } => probe,
        }
    }

    pub fn json(&self) -> Value {
        let mut o = Map::new();
        match self {
            Result::Sent {
                at,
                probe,
                status,
                rtt_ms,
                reason,
                details,
            } => {
                o.insert("record".into(), "result".into());
                o.insert("at".into(), at.rfc3339().into());
                o.insert("probe".into(), probe.clone().into());
                let s = match status {
                    Status::Success => "success",
                    Status::Failure => "failure",
                };
                o.insert("status".into(), s.into());
                if let Some(r) = rtt_ms {
                    o.insert("rtt_ms".into(), num(*r));
                }
                if let Some(r) = reason {
                    o.insert("reason".into(), r.clone().into());
                }
                o.insert(
                    "details".into(),
                    normalized(&Value::Object(details.clone())),
                );
            }
            Result::Skipped { at, probe, reason } => {
                o.insert("record".into(), "skipped".into());
                o.insert("at".into(), at.rfc3339().into());
                o.insert("probe".into(), probe.clone().into());
                o.insert("reason".into(), reason.clone().into());
            }
        }
        Value::Object(o)
    }

    /// Its line under [`RESULT_COLUMNS`], with the `\n`.
    pub fn csv(&self) -> String {
        let j = self.json();
        let cell = |k: &str| match &j[k] {
            Value::Null => String::new(),
            Value::String(s) => field(s),
            // serde_json's Map is a BTreeMap here, so `details` comes out with its keys sorted.
            v @ Value::Object(_) => field(&v.to_string()),
            v => v.to_string(),
        };
        let mut line: Vec<String> = RESULT_COLUMNS.iter().map(|k| cell(k)).collect();
        if matches!(self, Result::Skipped { .. }) {
            line[6] = String::new();
        }
        line.join(",") + "\n"
    }

    pub fn from_json(v: &Value) -> Option<Result> {
        let s = |k: &str| v[k].as_str().map(str::to_string);
        let at = At::parse(v["at"].as_str()?)?;
        let probe = s("probe")?;
        match v["record"].as_str()? {
            "skipped" => Some(Result::Skipped {
                at,
                probe,
                reason: s("reason")?,
            }),
            "result" => Some(Result::Sent {
                at,
                probe,
                status: match v["status"].as_str()? {
                    "success" => Status::Success,
                    "failure" => Status::Failure,
                    _ => return None,
                },
                rtt_ms: v["rtt_ms"].as_f64(),
                reason: s("reason"),
                details: v["details"].as_object().cloned().unwrap_or_default(),
            }),
            _ => None,
        }
    }

    /// One CSV line's fields, named by `header`.
    pub fn from_csv(header: &[String], row: &[String]) -> Option<Result> {
        let mut o = Map::new();
        for (k, c) in header.iter().zip(row) {
            if c.is_empty() {
                continue;
            }
            let v = match k.as_str() {
                "rtt_ms" => num(c.parse().ok()?),
                "details" => serde_json::from_str(c).ok()?,
                _ => c.clone().into(),
            };
            o.insert(k.clone(), v);
        }
        Result::from_json(&Value::Object(o))
    }
}

/// One Finding of the Verdict shown.
#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    /// The rule's id; `None` for All clear.
    pub rule: Option<String>,
    pub domain: String,
    /// `Ok`, `Warn` or `Crit`.
    pub severity: String,
    pub headline: String,
}

/// The Verdict record's keys: `record`, `at` and `findings`.
pub fn verdict(at: At, findings: &[Finding]) -> Map<String, Value> {
    let f: Vec<Value> = findings
        .iter()
        .map(|f| {
            let mut o = Map::new();
            if let Some(r) = &f.rule {
                o.insert("rule".into(), r.clone().into());
            }
            o.insert("domain".into(), f.domain.clone().into());
            o.insert("severity".into(), f.severity.clone().into());
            o.insert("headline".into(), f.headline.clone().into());
            Value::Object(o)
        })
        .collect();
    let mut o = Map::new();
    o.insert("record".into(), "verdict".into());
    o.insert("at".into(), at.rfc3339().into());
    o.insert("findings".into(), f.into());
    o
}

/// One Row of an Archive.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub key: String,
    pub interface: Option<String>,
    pub gateway: Option<String>,
    pub archive: String,
    pub start: u64,
    pub step_s: u64,
    pub n: u64,
    /// Network Probes only, as is `loss`.
    pub lost: Option<u64>,
    pub sum: f64,
    pub min: f64,
    pub max: f64,
    pub avg: Option<f64>,
    pub p50: Option<f64>,
    pub p95: Option<f64>,
    pub p99: Option<f64>,
}

impl Row {
    fn cells(&self) -> [(&'static str, Option<Value>); 17] {
        let values = self.n > 0;
        let n = |v: Option<f64>| v.filter(|_| values).map(num);
        [
            ("record", Some("row".into())),
            ("key", Some(self.key.clone().into())),
            ("interface", self.interface.clone().map(Into::into)),
            ("gateway", self.gateway.clone().map(Into::into)),
            ("archive", Some(self.archive.clone().into())),
            ("start", Some(At::secs(self.start).rfc3339().into())),
            ("step_s", Some(self.step_s.into())),
            ("n", Some(self.n.into())),
            ("lost", self.lost.map(Into::into)),
            ("sum", Some(num(self.sum))),
            ("min", n(Some(self.min))),
            ("max", n(Some(self.max))),
            (
                "loss",
                self.lost
                    .filter(|l| self.n + l > 0)
                    .map(|l| num(l as f64 / (self.n + l) as f64)),
            ),
            ("avg", n(self.avg)),
            ("p50", n(self.p50)),
            ("p95", n(self.p95)),
            ("p99", n(self.p99)),
        ]
    }

    pub fn json(&self) -> Value {
        Value::Object(
            self.cells()
                .into_iter()
                .filter_map(|(k, v)| Some((k.to_string(), v?)))
                .collect(),
        )
    }

    /// Its line under [`ROW_COLUMNS`], with the `\n`.
    pub fn csv(&self) -> String {
        let line: Vec<String> = self
            .cells()
            .into_iter()
            .map(|(_, v)| match v {
                None => String::new(),
                Some(Value::String(s)) => field(&s),
                Some(v) => v.to_string(),
            })
            .collect();
        line.join(",") + "\n"
    }
}

/// A CSV field, quoted when it holds a comma, a quote or a line break (RFC 4180).
pub fn field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// One CSV line's fields (RFC 4180, without line breaks inside fields).
pub fn split(line: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut quoted = false;
    let mut chars = line.trim_end_matches(['\r', '\n']).chars().peekable();
    while let Some(c) = chars.next() {
        match (c, quoted) {
            ('"', true) if chars.peek() == Some(&'"') => {
                chars.next();
                out.last_mut().unwrap().push('"');
            }
            ('"', _) => quoted = !quoted,
            (',', false) => out.push(String::new()),
            _ => out.last_mut().unwrap().push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_round_trip_at_either_precision() {
        for s in [
            "2026-12-14T13:00:01Z",
            "2026-12-14T13:00:01.250Z",
            "1970-01-01T00:00:00Z",
        ] {
            assert_eq!(At::parse(s).unwrap().rfc3339(), s);
        }
        assert_eq!(At::secs(1_800_000_000).rfc3339(), "2027-01-15T08:00:00Z");
    }

    #[test]
    fn csv_fields_split_back() {
        let s = "a,\"b, \"\"c\"\"\",,d";
        assert_eq!(split(s), ["a", "b, \"c\"", "", "d"]);
    }
}
