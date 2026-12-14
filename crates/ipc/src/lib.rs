//! How blinkengraphs' programs talk: the command line (`blinkengraphs.exe`), the tray
//! (`blinkengraphs-tray.exe`) and, later, the service (ADR 0024, ADR 0025).
//!
//! One JSON object per line over a named pipe. Each side first sends a [`Hello`]; the
//! [`Hello`] and [`Request::Quit`] never change, so any two versions can always identify each
//! other and ask the other to step aside.

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::io::{self, BufRead, Write};

#[cfg(windows)]
pub mod pipe;

/// The protocol this build speaks. Bump it only for a change an older peer can't ignore;
/// a new optional field doesn't need it.
pub const PROTOCOL: u32 = 2;
/// The oldest protocol this build still understands.
pub const OLDEST: u32 = 1;

/// The tray's executable, next to the command line's.
pub const TRAY_EXE: &str = "blinkengraphs-tray.exe";

/// Which program is speaking.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Role {
    Cli,
    Tray,
    Service,
}

/// The first line each side sends. Frozen: fields may be added, never removed or changed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Hello {
    pub role: Role,
    /// Protocols spoken, oldest and newest.
    pub protocols: [u32; 2],
    /// The release, such as `4.3.0`.
    pub version: String,
    /// The commit it was built from, or empty.
    #[serde(default)]
    pub build: String,
    pub pid: u32,
}

impl Hello {
    pub fn me(role: Role) -> Hello {
        Hello {
            role,
            protocols: [OLDEST, PROTOCOL],
            version: model::VERSION.into(),
            build: env!("BLINKENGRAPHS_BUILD").into(),
            pid: std::process::id(),
        }
    }
}

/// What a client asks after the Hellos.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "request", rename_all = "kebab-case")]
pub enum Request {
    /// What the tray measures now.
    Status,
    /// Save and exit. Frozen, like [`Hello`].
    Quit,
    /// The tray's settings, as TOML (protocol 2).
    Get,
    /// Set each dotted key to its value and reset each of `reset` to its default, as the
    /// Settings tab would: applied, saved, and answered with the new settings (protocol 2).
    Set {
        set: Vec<(String, String)>,
        reset: Vec<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "response", rename_all = "kebab-case")]
pub enum Response {
    Status(Box<Status>),
    Quitting,
    Config { toml: String },
    Error { message: String },
}

/// A snapshot of what the tray shows: the Verdict, the Meters' readouts and each Link's Probes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Status {
    /// Unix seconds when it was taken.
    pub at: u64,
    pub paused: bool,
    pub findings: Vec<Finding>,
    pub sections: Vec<SectionStatus>,
    pub links: Vec<LinkStatus>,
    /// Public Addresses, IPv4 then IPv6, where known.
    pub public: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Finding {
    /// The rule's id, such as `isp-loss`; none for All clear.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
    /// `Ok`, `Warn` or `Crit`.
    pub severity: String,
    /// The Fault Domain, such as `LocalLoad`.
    pub domain: String,
    pub headline: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SectionStatus {
    /// `CPU`, `MEM`, `NET`, `DISK` or `PING`, as the Strip labels them.
    pub section: String,
    /// The Strip's readout, such as `18%`.
    pub value: String,
    /// The tray icon's tooltip line, such as `CPU 18%`.
    pub detail: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LinkStatus {
    pub alias: String,
    /// `ethernet`, `wifi`, `vpn` or `other`.
    pub kind: String,
    /// The Link the Verdict speaks for.
    pub followed: bool,
    pub probes: Vec<ProbeStatus>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProbeStatus {
    /// Such as `icmp 1.1.1.1`.
    pub probe: String,
    /// 0 to 1 over the recent window.
    pub loss: f32,
    pub rtt_ms: Option<f32>,
    pub baseline_ms: Option<f32>,
    pub jitter_ms: Option<f32>,
    /// The OS refused to send it, as a VPN's firewall does to other adapters: no stats.
    pub denied: bool,
}

/// Writes `msg` as one line.
pub fn send<T: Serialize>(w: &mut impl Write, msg: &T) -> io::Result<()> {
    let mut line = serde_json::to_vec(msg).map_err(io::Error::other)?;
    line.push(b'\n');
    w.write_all(&line)?;
    w.flush()
}

/// Reads one line as `T`; `Ok(None)` at end of stream.
pub fn recv<T: DeserializeOwned>(r: &mut impl BufRead) -> io::Result<Option<T>> {
    let mut line = String::new();
    if r.read_line(&mut line)? == 0 {
        return Ok(None);
    }
    serde_json::from_str(&line)
        .map(Some)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// The newest protocol both speak, if any.
pub fn agree(a: &Hello, b: &Hello) -> Option<u32> {
    let low = a.protocols[0].max(b.protocols[0]);
    let high = a.protocols[1].min(b.protocols[1]);
    (low <= high).then_some(high)
}

/// What the command line does on meeting a tray (ADR 0024).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Meeting {
    Proceed,
    /// The tray is another version: two versions sharing one History database and `config.toml`
    /// could corrupt either, so nothing but `version`, `quit` and `restart` runs.
    Mismatch(String),
}

pub fn meet(cli: &Hello, tray: &Hello) -> Meeting {
    if cli.version == tray.version {
        Meeting::Proceed
    } else {
        Meeting::Mismatch(format!(
            "the tray is {}, this command line is {}; run `blinkengraphs restart` to run {} for both",
            tray.version, cli.version, cli.version
        ))
    }
}

/// Whether release `a` is newer than `b`. A version that doesn't parse is never newer.
pub fn newer(a: &str, b: &str) -> bool {
    match (semver(a), semver(b)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

/// The release numbers, then the prerelease's build number: a release sorts above every
/// prerelease of it (`u64::MAX`), and a prerelease with no number below numbered ones.
fn semver(v: &str) -> Option<(u64, u64, u64, u64)> {
    let v = v.split('+').next()?;
    let (core, pre) = v.split_once('-').map_or((v, None), |(c, p)| (c, Some(p)));
    let mut it = core.split('.').map(|p| p.parse::<u64>().ok());
    let build = match pre {
        None => u64::MAX,
        Some(p) => p
            .rsplit('.')
            .next()
            .and_then(|n| n.parse().ok())
            .unwrap_or(0),
    };
    Some((it.next()??, it.next()??, it.next()??, build))
}

/// Answers one client: Hellos, then each request until it hangs up. Returns after a Quit
/// has been answered, with `true`, so the caller can exit.
pub fn serve(
    r: &mut impl BufRead,
    w: &mut impl Write,
    me: &Hello,
    mut answer: impl FnMut(&Request) -> Response,
) -> io::Result<bool> {
    let Some(client) = recv::<Hello>(r)? else {
        return Ok(false);
    };
    send(w, me)?;
    if agree(me, &client).is_none() {
        // Quit is frozen, so even a peer with no protocol in common may ask it.
        let quit = matches!(recv::<Request>(r), Ok(Some(Request::Quit)));
        if quit {
            send(w, &answer(&Request::Quit))?;
        }
        return Ok(quit);
    }
    loop {
        let Some(v) = recv::<serde_json::Value>(r)? else {
            return Ok(false);
        };
        let reply = match serde_json::from_value::<Request>(v) {
            Ok(req) => {
                let quit = req == Request::Quit;
                let reply = answer(&req);
                if quit {
                    send(w, &reply)?;
                    return Ok(true);
                }
                reply
            }
            Err(e) => Response::Error {
                message: format!("unknown request: {e}"),
            },
        };
        send(w, &reply)?;
    }
}

/// The client side of the Hellos: sends ours and returns theirs.
pub fn greet(r: &mut impl BufRead, w: &mut impl Write, me: &Hello) -> io::Result<Hello> {
    send(w, me)?;
    recv(r)?.ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "no Hello"))
}

/// One request and its answer.
pub fn ask(r: &mut impl BufRead, w: &mut impl Write, req: &Request) -> io::Result<Response> {
    send(w, req)?;
    recv(r)?.ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "no answer"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufReader, Cursor};

    fn hello(role: Role, version: &str, protocols: [u32; 2]) -> Hello {
        Hello {
            role,
            protocols,
            version: version.into(),
            build: String::new(),
            pid: 1,
        }
    }

    #[test]
    fn the_hello_and_quit_are_frozen() {
        let h = hello(Role::Tray, "4.3.0", [1, 1]);
        assert_eq!(
            serde_json::to_string(&h).unwrap(),
            r#"{"role":"tray","protocols":[1,1],"version":"4.3.0","build":"","pid":1}"#
        );
        assert_eq!(
            serde_json::to_string(&Request::Quit).unwrap(),
            r#"{"request":"quit"}"#
        );
        // A newer peer's extra fields are ignored.
        let newer: Hello = serde_json::from_str(
            r#"{"role":"service","protocols":[1,7],"version":"9.0.0","pid":2,"extra":true}"#,
        )
        .unwrap();
        assert_eq!(newer.protocols, [1, 7]);
    }

    #[test]
    fn peers_agree_on_the_newest_shared_protocol() {
        let a = hello(Role::Cli, "1.0.0", [1, 3]);
        assert_eq!(agree(&a, &hello(Role::Tray, "1.0.0", [2, 5])), Some(3));
        assert_eq!(agree(&a, &hello(Role::Tray, "1.0.0", [4, 5])), None);
    }

    #[test]
    fn versions_compare_as_releases() {
        assert!(newer("4.10.0", "4.9.9"));
        assert!(newer("5.0.0", "4.99.0"));
        assert!(!newer("4.2.1", "4.2.1"));
        assert!(!newer("4.2.0", "4.2.1"));
        assert!(!newer("dev", "4.2.1"));
        assert!(newer("4.3.0-rc.1", "4.2.1"));
    }

    #[test]
    fn a_prerelease_sorts_below_its_release_and_above_earlier_builds() {
        assert!(newer("5.0.0-prerelease.124", "5.0.0-prerelease.123"));
        assert!(newer("5.0.0-prerelease.9", "4.2.1"));
        assert!(newer("5.0.0", "5.0.0-prerelease.124"));
        assert!(!newer("5.0.0-prerelease.124", "5.0.0"));
        assert!(!newer("5.0.0-prerelease.7", "5.0.0-prerelease.7"));
    }

    #[test]
    fn only_the_same_version_proceeds() {
        let cli = hello(Role::Cli, "5.2.0", [1, 2]);
        assert_eq!(
            meet(&cli, &hello(Role::Tray, "5.2.0", [1, 2])),
            Meeting::Proceed
        );
        for other in ["5.1.0", "5.3.0", "5.2.0-prerelease.80"] {
            match meet(&cli, &hello(Role::Tray, other, [1, 2])) {
                Meeting::Mismatch(m) => {
                    assert!(
                        m.contains(other) && m.contains("blinkengraphs restart"),
                        "{m}"
                    )
                }
                m => panic!("{other}: {m:?}"),
            }
        }
    }

    /// Runs `serve` over a scripted client and returns what the server wrote, line by line.
    fn session(client: &[String]) -> (Vec<String>, bool) {
        let input = client.join("\n") + "\n";
        let mut r = BufReader::new(Cursor::new(input.into_bytes()));
        let mut w = Vec::new();
        let me = hello(Role::Tray, "4.3.0", [1, 1]);
        let quit = serve(&mut r, &mut w, &me, |req| match req {
            Request::Status => Response::Status(Box::new(Status {
                at: 7,
                ..Default::default()
            })),
            Request::Quit => Response::Quitting,
            Request::Get => Response::Config {
                toml: "hotkey = \"x\"".into(),
            },
            Request::Set { set, .. } => Response::Error {
                message: format!("{} keys", set.len()),
            },
        })
        .unwrap();
        let out = String::from_utf8(w).unwrap();
        (out.lines().map(String::from).collect(), quit)
    }

    fn json<T: Serialize>(v: &T) -> String {
        serde_json::to_string(v).unwrap()
    }

    #[test]
    fn the_server_answers_after_the_hellos_and_stops_on_quit() {
        let cli = hello(Role::Cli, "4.3.0", [1, 1]);
        let (out, quit) = session(&[
            json(&cli),
            json(&Request::Status),
            r#"{"request":"from-the-future"}"#.into(),
            json(&Request::Quit),
            json(&Request::Status),
        ]);
        assert!(quit);
        assert_eq!(out.len(), 4, "{out:?}");
        let tray: Hello = serde_json::from_str(&out[0]).unwrap();
        assert_eq!(tray.role, Role::Tray);
        let status: Response = serde_json::from_str(&out[1]).unwrap();
        assert!(matches!(status, Response::Status(s) if s.at == 7));
        let unknown: Response = serde_json::from_str(&out[2]).unwrap();
        assert!(matches!(unknown, Response::Error { .. }));
        assert_eq!(out[3], json(&Response::Quitting));
    }

    #[test]
    fn protocol_2_gets_and_sets_settings() {
        let set = Request::Set {
            set: vec![("appearance.theme.dark".into(), "dracula".into())],
            reset: vec!["hotkey".into()],
        };
        assert_eq!(
            json(&set),
            r#"{"request":"set","set":[["appearance.theme.dark","dracula"]],"reset":["hotkey"]}"#
        );
        let cli = hello(Role::Cli, "4.3.0", [1, 1]);
        let (out, _) = session(&[json(&cli), json(&Request::Get), json(&set)]);
        assert_eq!(
            out[1],
            json(&Response::Config {
                toml: "hotkey = \"x\"".into()
            })
        );
        assert!(out[2].contains("1 keys"), "{out:?}");
    }

    #[test]
    fn a_client_with_no_shared_protocol_may_only_quit() {
        let far = hello(Role::Cli, "9.0.0", [5, 6]);
        let (out, quit) = session(&[json(&far), json(&Request::Status)]);
        assert!(!quit);
        assert_eq!(
            out.len(),
            1,
            "only the Hello, so the client can say why: {out:?}"
        );
        let (out, quit) = session(&[json(&far), json(&Request::Quit)]);
        assert!(quit);
        assert_eq!(out[1], json(&Response::Quitting));
    }
}
