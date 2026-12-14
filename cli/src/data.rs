//! `export` and `series`: read History straight from its database, read-only. Its WAL lets a
//! reader run beside the tray's writes; the version check is the caller's (ADR 0024).

use history::{Filter, Format};
use std::io::Write;

#[derive(Debug, Default, PartialEq)]
pub struct Query {
    pub since: Option<String>,
    pub until: Option<String>,
    pub series: Vec<String>,
    pub resolution: Option<String>,
}

#[derive(Debug, PartialEq)]
pub struct Export {
    /// `-` is stdout; `None` is a new file in the current directory.
    pub path: Option<String>,
    pub format: Option<Format>,
    pub query: Query,
}

pub const QUERY_FLAGS: [&str; 4] = ["--since", "--until", "--series", "--resolution"];

/// Parses one of [`QUERY_FLAGS`] and its value into `q`.
pub fn query_flag(q: &mut Query, flag: &str, value: Option<&String>) -> Result<(), String> {
    let want = || value.cloned().ok_or(format!("{flag} needs a value"));
    match flag {
        "--since" => q.since = Some(want()?),
        "--until" => q.until = Some(want()?),
        "--series" => q.series.push(want()?),
        "--resolution" => {
            let v = want()?;
            if !["5m", "1h", "1d"].contains(&v.as_str()) {
                return Err("--resolution is 5m, 1h or 1d".into());
            }
            q.resolution = Some(v);
        }
        _ => unreachable!("{flag} is not a query flag"),
    }
    Ok(())
}

fn filter(q: &Query, now: u64) -> Result<Filter, String> {
    let when = |s: &Option<String>| s.as_deref().map(|s| when(s, now)).transpose();
    let (since, until) = (when(&q.since)?, when(&q.until)?);
    if let (Some(a), Some(b)) = (since, until)
        && a > b
    {
        return Err("--since is after --until".into());
    }
    Ok(Filter {
        since,
        until,
        series: q.series.clone(),
        archive: q.resolution.as_deref().map(archive).transpose()?,
    })
}

/// The archive whose step is `res`, from the spec's defaults.
fn archive(res: &str) -> Result<usize, String> {
    let step = match res {
        "5m" => 300,
        "1h" => 3600,
        _ => 86_400,
    };
    config::defaults::get()
        .history
        .archives
        .iter()
        .position(|a| a.step_s == step)
        .ok_or(format!("no {res} archive"))
}

/// An archive's name as a resolution, `5m` for A1.
fn resolution(archive: &str) -> String {
    let i = match archive {
        "A1" => 0,
        "A2" => 1,
        "A3" => 2,
        _ => return archive.into(),
    };
    match config::defaults::get()
        .history
        .archives
        .get(i)
        .map(|a| a.step_s)
    {
        Some(s) if s % 86_400 == 0 => format!("{}d", s / 86_400),
        Some(s) if s % 3600 == 0 => format!("{}h", s / 3600),
        Some(s) => format!("{}m", s / 60),
        None => archive.into(),
    }
}

/// A time for `--since` and `--until`: an age (`90s`, `30m`, `24h`, `7d`, `2w`) before
/// `now`, or a UTC date or date and time (`2026-12-01`, `2026-12-01T09:30`, `…:00Z`).
pub fn when(s: &str, now: u64) -> Result<u64, String> {
    let bad = || format!("{s}: give an age like 24h or 7d, or a UTC date like 2026-12-01T09:30");
    if let Some(unit) = s.chars().last().filter(char::is_ascii_alphabetic)
        && let Ok(n) = s[..s.len() - 1].parse::<u64>()
        && !s.contains('-')
    {
        let secs = match unit {
            's' => 1,
            'm' => 60,
            'h' => 3600,
            'd' => 86_400,
            'w' => 604_800,
            _ => return Err(bad()),
        };
        return Ok(now.saturating_sub(n.saturating_mul(secs)));
    }
    let s2 = s.trim_end_matches('Z');
    let (date, time) = s2.split_once(['T', ' ']).unwrap_or((s2, "00:00"));
    let d: Vec<i64> = date
        .split('-')
        .map(|p| p.parse().map_err(|_| bad()))
        .collect::<Result<_, _>>()?;
    let t: Vec<i64> = time
        .split(':')
        .map(|p| p.parse().map_err(|_| bad()))
        .collect::<Result<_, _>>()?;
    let ([y, m, day], [h, min, sec @ ..]) = (d.as_slice(), t.as_slice()) else {
        return Err(bad());
    };
    let sec = match sec {
        [] => 0,
        [s] => *s,
        _ => return Err(bad()),
    };
    if !(1..=12).contains(m)
        || !(1..=31).contains(day)
        || !(0..24).contains(h)
        || !(0..60).contains(min)
        || !(0..60).contains(&sec)
    {
        return Err(bad());
    }
    // Days from the civil date: https://howardhinnant.github.io/date_algorithms.html#days_from_civil
    let y = if *m <= 2 { y - 1 } else { *y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    u64::try_from(days * 86_400 + h * 3600 + min * 60 + sec).map_err(|_| bad())
}

/// `blinkengraphs-history-20261203T0915Z.csv`: no colons, which Windows file names can't hold.
pub fn default_name(now: u64, format: Format) -> String {
    let stamp: String = history::utc_string(now)
        .chars()
        .filter(|c| *c != '-' && *c != ':')
        .collect();
    let stamp = stamp.trim_end_matches("00Z").to_string() + "Z";
    let ext = if format == Format::Jsonl {
        "jsonl"
    } else {
        "csv"
    };
    format!("blinkengraphs-history-{stamp}.{ext}")
}

fn db() -> Result<std::path::PathBuf, String> {
    let db = config::history_db();
    if db.is_file() {
        Ok(db)
    } else {
        Err(format!("no History yet at {}", db.display()))
    }
}

pub fn export(e: &Export) -> Result<(), String> {
    let now = model::now();
    let f = filter(&e.query, now)?;
    let format = e.format.unwrap_or(match e.path.as_deref() {
        Some(p) if p.ends_with(".jsonl") || p.ends_with(".json") => Format::Jsonl,
        _ => Format::Csv,
    });
    let db = db()?;
    let aliases: std::collections::HashMap<u64, String> = probe::links()
        .into_iter()
        .map(|l| (l.id.luid, l.alias))
        .collect();
    let names = history::ExportNames {
        steps: config::Config::archive_steps(),
        interface: &|luid| aliases.get(&luid).cloned(),
    };
    if e.path.as_deref() == Some("-") {
        let stdout = std::io::stdout();
        let n = history::export(&db, &f, format, &names, &mut stdout.lock())
            .map_err(|e| e.to_string())?;
        eprintln!("{n} rows");
        return Ok(());
    }
    let path = match &e.path {
        Some(p) => std::path::PathBuf::from(p),
        None => std::path::PathBuf::from(default_name(now, format)),
    };
    // A name we chose never replaces a file; one the user typed does.
    let file = if e.path.is_none() {
        std::fs::File::create_new(&path)
    } else {
        std::fs::File::create(&path)
    }
    .map_err(|err| format!("{}: {err}", path.display()))?;
    let mut w = std::io::BufWriter::new(file);
    let n = history::export(&db, &f, format, &names, &mut w).map_err(|e| e.to_string())?;
    w.flush().map_err(|e| e.to_string())?;
    println!("Wrote {n} rows to {}", path.display());
    Ok(())
}

pub fn series(q: &Query, json: bool) -> Result<(), String> {
    let f = filter(q, model::now())?;
    let spans = history::spans(&db()?, &f).map_err(|e| e.to_string())?;
    if json {
        let v: Vec<serde_json::Value> = spans
            .iter()
            .map(|s| {
                serde_json::json!({
                    "series": s.series,
                    "resolution": resolution(s.archive),
                    "first": s.first,
                    "last": s.last,
                    "first_utc": history::utc_string(s.first),
                    "last_utc": history::utc_string(s.last),
                    "rows": s.rows,
                })
            })
            .collect();
        println!("{}", serde_json::Value::Array(v));
        return Ok(());
    }
    if spans.is_empty() {
        println!("No series in that range.");
        return Ok(());
    }
    let width = spans
        .iter()
        .map(|s| s.series.len())
        .max()
        .unwrap_or(6)
        .max(6);
    println!(
        "{:<width$}  {:<10}  {:<17}  {:<17}  {:>5}",
        "series", "resolution", "first (UTC)", "last (UTC)", "rows"
    );
    for s in &spans {
        let t = |x| history::utc_string(x).trim_end_matches(":00Z").to_string() + "Z";
        println!(
            "{:<width$}  {:<10}  {:<17}  {:<17}  {:>5}",
            s.series,
            resolution(s.archive),
            t(s.first),
            t(s.last),
            s.rows
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ages_and_utc_dates() {
        let now = 1_800_000_000;
        assert_eq!(when("24h", now), Ok(now - 86_400));
        assert_eq!(when("7d", now), Ok(now - 604_800));
        assert_eq!(when("90s", now), Ok(now - 90));
        assert_eq!(when("2027-01-15", now), Ok(1_800_000_000 - 8 * 3600));
        assert_eq!(when("2027-01-15T08:00", now), Ok(1_800_000_000));
        assert_eq!(when("2027-01-15T08:00:00Z", now), Ok(1_800_000_000));
        assert_eq!(when("2000-02-29", now), Ok(951_782_400));
        assert!(when("yesterday", now).is_err());
        assert!(when("5y", now).is_err());
        assert!(when("2027-13-01", now).is_err());
    }

    #[test]
    fn the_default_name_sorts_and_has_no_colons() {
        assert_eq!(
            default_name(1_800_000_000, Format::Csv),
            "blinkengraphs-history-20270115T0800Z.csv"
        );
        assert!(default_name(0, Format::Jsonl).ends_with(".jsonl"));
    }

    #[test]
    fn resolutions_name_the_spec_archives() {
        assert_eq!(resolution("A1"), "5m");
        assert_eq!(resolution("A2"), "1h");
        assert_eq!(resolution("A3"), "1d");
        assert_eq!(archive("1h"), Ok(1));
    }
}
