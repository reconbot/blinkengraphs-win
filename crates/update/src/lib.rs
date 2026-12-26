//! Finding a newer release on GitHub, and the last check's result (ADR 0028). The download,
//! its checks and the install are Windows-only, in [`win`].

mod flow;
mod notes;
mod step;
#[cfg(windows)]
pub mod win;

pub use flow::{Flow, Now, Ports, still_running};
pub use notes::{Group, Notes};
pub use step::{Bar, Stage, Step, mb};

use serde::{Deserialize, Serialize};
use std::{path::PathBuf, sync::OnceLock};

/// Twenty releases reach past the five kept prereleases to the newest stable one.
pub const RELEASES: &str =
    "https://api.github.com/repos/reconbot/blinkengraphs-win/releases?per_page=20";
/// How often the tray checks.
pub const EVERY_SECS: u64 = 86_400;
/// How soon it checks again after a failed one, such as at sign-in before the network is up.
pub const RETRY_SECS: u64 = 3600;
/// No MSI is near this; a bigger asset is not ours.
pub const MAX_MSI: u64 = 200 << 20;

/// A release to offer: newer than this one, and with an MSI for this machine.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offer {
    pub version: String,
    pub prerelease: bool,
    /// The release's page, for its notes.
    pub page: String,
    /// The MSI's file name and download URL.
    pub msi: String,
    pub url: String,
    /// Lowercase hex, from the asset's `digest` in the release API.
    pub sha256: String,
    pub size: u64,
    /// The change log since the running version, newest first.
    #[serde(default)]
    pub notes: Vec<Notes>,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    html_url: String,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    digest: Option<String>,
    size: u64,
}

/// What `update` and a refused setting say while [`managed`].
pub const MANAGED: &str =
    "updates are turned off by policy: DisableUpdates under SOFTWARE\\Policies\\blinkengraphs";

/// An administrator turned updates off (ADR 0029): no check, no offer, no install, and the
/// `updates` settings locked. Read once, so a policy change applies when the process restarts.
pub fn managed() -> bool {
    static MANAGED: OnceLock<bool> = OnceLock::new();
    *MANAGED.get_or_init(|| {
        #[cfg(windows)]
        return win::policy();
        #[cfg(not(windows))]
        false
    })
}

/// Refuses a change to any `updates` setting while `managed`.
pub fn guard<'a>(managed: bool, keys: impl IntoIterator<Item = &'a str>) -> Result<(), String> {
    let locked = |k: &str| k.is_empty() || k == "updates" || k.starts_with("updates.");
    match keys.into_iter().find(|k| locked(k)) {
        Some(k) if managed => Err(format!("{k}: {MANAGED}")),
        _ => Ok(()),
    }
}

/// The MSI's architecture in its file name.
pub fn arch() -> &'static str {
    if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x64"
    }
}

/// The newest release in `json` (the release list) newer than `current`, skipping drafts,
/// prereleases unless `prereleases`, and any without an `arch` MSI and its SHA-256.
pub fn pick(
    json: &str,
    current: &str,
    prereleases: bool,
    arch: &str,
) -> Result<Option<Offer>, String> {
    let releases: Vec<Release> =
        serde_json::from_str(json).map_err(|e| format!("reading the release list: {e}"))?;
    let mut best: Option<Offer> = None;
    let mut newer: Vec<(bool, Notes)> = Vec::new();
    for r in releases {
        if r.draft || (r.prerelease && !prereleases) {
            continue;
        }
        let version = r.tag_name.trim_start_matches('v').to_string();
        if !ipc::newer(&version, current) {
            continue;
        }
        let body = r.body.as_deref().unwrap_or_default();
        newer.push((r.prerelease, notes::parse(&version, body)));
        if best
            .as_ref()
            .is_some_and(|b| !ipc::newer(&version, &b.version))
        {
            continue;
        }
        let name = format!("blinkengraphs-{version}-{arch}.msi");
        let Some(a) = r.assets.into_iter().find(|a| a.name == name) else {
            continue;
        };
        let Some(sha256) = a.digest.as_deref().and_then(sha256_hex) else {
            continue;
        };
        if a.size == 0 || a.size > MAX_MSI || !a.browser_download_url.starts_with("https://") {
            continue;
        }
        best = Some(Offer {
            version,
            prerelease: r.prerelease,
            page: r.html_url,
            msi: name,
            url: a.browser_download_url,
            sha256,
            size: a.size,
            notes: Vec::new(),
        });
    }
    if let Some(b) = &mut best {
        // A prerelease's notes cover everything since the last release, so only the offered
        // one's are shown.
        newer.retain(|(pre, n)| {
            n.version == b.version || (!pre && ipc::newer(&b.version, &n.version))
        });
        b.notes = newer.into_iter().map(|(_, n)| n).collect();
        b.notes.sort_by(|a, b| {
            if ipc::newer(&a.version, &b.version) {
                std::cmp::Ordering::Less
            } else if ipc::newer(&b.version, &a.version) {
                std::cmp::Ordering::Greater
            } else {
                std::cmp::Ordering::Equal
            }
        });
    }
    Ok(best)
}

/// The hex of a `sha256:<64 hex>` digest, lowercased.
fn sha256_hex(digest: &str) -> Option<String> {
    let hex = digest.strip_prefix("sha256:")?;
    (hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())).then(|| hex.to_lowercase())
}

/// Lowercase hex of `bytes`.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The MSI's ProductVersion for a release version: numbers only, the prerelease's build
/// number fourth (ADR 0027). `None` for a version the release workflow doesn't make.
pub fn msi_version(version: &str) -> Option<String> {
    let (core, pre) = version
        .split_once('-')
        .map_or((version, None), |(c, p)| (c, Some(p)));
    let parts: Vec<&str> = core.split('.').collect();
    if parts.len() != 3 || parts.iter().any(|p| p.parse::<u32>().is_err()) {
        return None;
    }
    match pre {
        None => Some(core.to_string()),
        Some(p) => {
            let n = p.strip_prefix("prerelease.")?.parse::<u32>().ok()?;
            Some(format!("{core}.{n}"))
        }
    }
}

/// The tray's last check, which the command line reads without asking the tray.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checked {
    /// Unix seconds.
    pub at: u64,
    pub offer: Option<Offer>,
    /// Why the last check failed, if it did; the previous offer stands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl Checked {
    /// Never checked, a day since the last check or an hour since a failed one, or a clock
    /// that went backwards.
    pub fn due(&self, now: u64) -> bool {
        let every = if self.error.is_some() {
            RETRY_SECS
        } else {
            EVERY_SECS
        };
        self.at == 0 || now < self.at || now - self.at >= every
    }

    /// Takes in a check made at `at`. A failed one keeps the previous offer and says why.
    pub fn record(&mut self, at: u64, result: Result<Option<Offer>, String>) {
        self.at = at;
        match result {
            Ok(offer) => (self.offer, self.error) = (offer, None),
            Err(e) => self.error = Some(e),
        }
    }

    /// The offer, while it is still newer than `current`: after an update the old file
    /// names a version already installed.
    pub fn newer_than(&self, current: &str) -> Option<&Offer> {
        self.offer
            .as_ref()
            .filter(|o| ipc::newer(&o.version, current))
    }

    pub fn load() -> Checked {
        std::fs::read_to_string(dir().join("latest.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(dir())?;
        let tmp = dir().join("latest.json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(tmp, dir().join("latest.json"))
    }
}

/// `%LOCALAPPDATA%\blinkengraphs\updates`: downloads are machine-local, not roaming.
pub fn dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("blinkengraphs")
        .join("updates")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offer(version: &str) -> Offer {
        Offer {
            version: version.into(),
            prerelease: false,
            page: String::new(),
            msi: format!("blinkengraphs-{version}-x64.msi"),
            url: String::new(),
            sha256: String::new(),
            size: 0,
            notes: Vec::new(),
        }
    }

    #[test]
    fn a_check_just_made_replaces_the_offer_and_a_failed_one_keeps_it() {
        let mut c = Checked {
            at: 1,
            offer: Some(offer("7.0.0")),
            error: None,
        };
        c.record(2, Ok(Some(offer("7.1.0"))));
        assert_eq!(
            (c.at, c.offer.clone(), c.error.clone()),
            (2, Some(offer("7.1.0")), None)
        );
        c.record(3, Err("offline".into()));
        assert_eq!(
            c.offer,
            Some(offer("7.1.0")),
            "a failed check keeps what was found"
        );
        assert_eq!(c.error.as_deref(), Some("offline"));
        c.record(4, Ok(None));
        assert_eq!(
            (c.offer.clone(), c.error.clone()),
            (None, None),
            "nothing newer clears it"
        );
    }

    fn release(tag: &str, pre: bool, draft: bool, assets: &str) -> String {
        format!(
            r#"{{"tag_name":"{tag}","draft":{draft},"prerelease":{pre},"html_url":"https://github.com/r/{tag}","assets":[{assets}]}}"#
        )
    }

    fn msi(version: &str, arch: &str) -> String {
        format!(
            r#"{{"name":"blinkengraphs-{version}-{arch}.msi","browser_download_url":"https://github.com/d/{version}-{arch}.msi","digest":"sha256:{}","size":9000000}}"#,
            "AB".repeat(32)
        )
    }

    fn list(rs: &[String]) -> String {
        format!("[{}]", rs.join(","))
    }

    #[test]
    fn offers_the_newest_stable_release_for_this_arch() {
        let json = list(&[
            release(
                "v5.2.1-prerelease.90",
                true,
                false,
                &msi("5.2.1-prerelease.90", "x64"),
            ),
            release(
                "v5.2.0",
                false,
                false,
                &[msi("5.2.0", "x64"), msi("5.2.0", "arm64")].join(","),
            ),
            release("v5.1.0", false, false, &msi("5.1.0", "x64")),
        ]);
        let o = pick(&json, "5.1.0", false, "arm64").unwrap().unwrap();
        assert_eq!(o.version, "5.2.0");
        assert_eq!(o.msi, "blinkengraphs-5.2.0-arm64.msi");
        assert_eq!(o.sha256, "ab".repeat(32));
        assert!(!o.prerelease);
    }

    #[test]
    fn prereleases_only_when_opted_in() {
        let json = list(&[
            release(
                "v5.2.1-prerelease.90",
                true,
                false,
                &msi("5.2.1-prerelease.90", "x64"),
            ),
            release("v5.2.0", false, false, &msi("5.2.0", "x64")),
        ]);
        let o = pick(&json, "5.2.0", true, "x64").unwrap().unwrap();
        assert_eq!(o.version, "5.2.1-prerelease.90");
        assert!(o.prerelease);
        assert_eq!(pick(&json, "5.2.0", false, "x64").unwrap(), None);
    }

    #[test]
    fn a_prerelease_build_is_offered_its_release() {
        let json = list(&[release("v5.2.0", false, false, &msi("5.2.0", "x64"))]);
        let o = pick(&json, "5.2.0-prerelease.88", false, "x64").unwrap();
        assert_eq!(o.unwrap().version, "5.2.0");
    }

    #[test]
    fn skips_drafts_older_releases_and_unusable_assets() {
        let no_digest = r#"{"name":"blinkengraphs-5.4.0-x64.msi","browser_download_url":"https://x/y","size":10}"#;
        let http = msi("5.5.0", "x64").replace("https://", "http://");
        let json = list(&[
            release("v5.3.0", false, true, &msi("5.3.0", "x64")),
            release("v5.4.0", false, false, no_digest),
            release("v5.5.0", false, false, &http),
            release("v5.0.0", false, false, &msi("5.0.0", "x64")),
            release("v5.1.0", false, false, &msi("5.1.0", "arm64")),
        ]);
        assert_eq!(pick(&json, "5.0.0", false, "x64").unwrap(), None);
    }

    #[test]
    fn a_broken_list_is_an_error() {
        assert!(pick("{\"message\":\"rate limited\"}", "5.0.0", false, "x64").is_err());
    }

    #[test]
    fn msi_versions_follow_adr_0027() {
        assert_eq!(msi_version("5.2.0").as_deref(), Some("5.2.0"));
        assert_eq!(
            msi_version("5.2.0-prerelease.123").as_deref(),
            Some("5.2.0.123")
        );
        assert_eq!(msi_version("5.2"), None);
        assert_eq!(msi_version("5.2.0-beta.1"), None);
    }

    #[test]
    fn checks_once_a_day() {
        let c = Checked {
            at: 1_000_000,
            ..Default::default()
        };
        assert!(!c.due(1_000_000 + EVERY_SECS - 1));
        assert!(c.due(1_000_000 + EVERY_SECS));
        assert!(c.due(999_999));
        assert!(Checked::default().due(5));
    }

    #[test]
    fn a_failed_check_is_due_again_in_an_hour() {
        let c = Checked {
            at: 1_000_000,
            error: Some("offline".into()),
            ..Default::default()
        };
        assert!(!c.due(1_000_000 + RETRY_SECS - 1));
        assert!(c.due(1_000_000 + RETRY_SECS));
    }

    /// The versions whose notes an offer to `current` carries.
    fn noted(releases: &[(&str, bool)], current: &str, prereleases: bool) -> Vec<String> {
        let rs: Vec<String> = releases
            .iter()
            .map(|(v, pre)| release(&format!("v{v}"), *pre, false, &msi(v, "x64")))
            .collect();
        let o = pick(&list(&rs), current, prereleases, "x64")
            .unwrap()
            .unwrap();
        o.notes.into_iter().map(|n| n.version).collect()
    }

    #[test]
    fn notes_cover_every_release_since_this_one_newest_first() {
        let rs = [
            ("5.3.1-prerelease.99", true),
            ("5.2.0", false),
            ("5.3.0", false),
            ("5.1.0", false),
        ];
        assert_eq!(noted(&rs, "5.1.0", false), ["5.3.0", "5.2.0"]);
    }

    #[test]
    fn a_prerelease_offer_leaves_out_the_prereleases_before_it() {
        let rs = [
            ("5.3.1-prerelease.99", true),
            ("5.3.1-prerelease.98", true),
            ("5.3.0", false),
        ];
        assert_eq!(noted(&rs, "5.2.0", true), ["5.3.1-prerelease.99", "5.3.0"]);
    }

    #[test]
    fn a_cached_offer_from_before_notes_still_loads() {
        let mut v = serde_json::to_value(offer("7.0.0")).unwrap();
        v.as_object_mut().unwrap().remove("notes");
        assert_eq!(serde_json::from_value::<Offer>(v).unwrap(), offer("7.0.0"));
    }

    #[test]
    fn a_managed_install_locks_only_the_updates_settings() {
        assert!(guard(true, ["updates.check"]).is_err());
        assert!(guard(true, ["hotkey", "updates"]).is_err());
        assert!(guard(true, ["hotkey", "updates_x"]).is_ok());
        assert!(guard(false, ["updates.check"]).is_ok());
    }

    #[test]
    fn an_installed_offer_is_no_longer_offered() {
        let json = list(&[release("v5.2.0", false, false, &msi("5.2.0", "x64"))]);
        let c = Checked {
            at: 1,
            offer: pick(&json, "5.1.0", false, "x64").unwrap(),
            error: None,
        };
        assert!(c.newer_than("5.1.0").is_some());
        assert!(c.newer_than("5.2.0").is_none());
    }
}
