//! The change log the Panel shows with an offer: release bodies cut down to what changed
//! (ADR 0050).

use serde::{Deserialize, Serialize};

/// One release's changes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notes {
    pub version: String,
    /// In the release's order; empty for a release that names no change.
    pub groups: Vec<Group>,
}

/// The changes under one heading, such as Features.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Group {
    pub title: String,
    pub items: Vec<String>,
}

/// Reads a release body as release-please and `prerelease_notes.py` write it: `###` headings
/// over `*` items. The screenshots and download help after them are left out.
pub fn parse(version: &str, body: &str) -> Notes {
    let mut groups: Vec<Group> = Vec::new();
    let mut inside = false;
    for line in body.lines() {
        if let Some(title) = line.strip_prefix("### ") {
            // "### ⚠ BREAKING CHANGES"
            let title = title.trim_start_matches(|c: char| !c.is_alphanumeric());
            let title = if title.trim() == "BREAKING CHANGES" {
                "Breaking changes"
            } else {
                title.trim()
            };
            inside = true;
            groups.push(Group {
                title: title.into(),
                items: Vec::new(),
            });
        } else if line.starts_with("## ") || line.starts_with("<!--") {
            inside = false;
        } else if let (true, Some(g), Some(item)) = (
            inside,
            groups.last_mut(),
            line.strip_prefix("* ").or_else(|| line.strip_prefix("- ")),
        ) {
            let item = plain(item);
            if !item.is_empty() {
                g.items.push(item);
            }
        }
    }
    groups.retain(|g| !g.items.is_empty());
    Notes {
        version: version.into(),
        groups,
    }
}

/// "**panel:** the Panel … ([#145](…)) ([2bdc1c4](…))" as "The Panel …".
fn plain(item: &str) -> String {
    let mut s = item.trim();
    // The commit's scope names a part of the code, not of the app.
    if let Some((_, rest)) = s.strip_prefix("**").and_then(|r| r.split_once(":** ")) {
        s = rest;
    }
    // The issue and commit links release-please ends an item with.
    if let Some(at) = [" ([#", " ([", ", closes [#"]
        .iter()
        .filter_map(|p| s.find(p))
        .min()
    {
        s = &s[..at];
    }
    let mut out = String::new();
    let mut rest = s;
    while let Some((before, link)) = rest.split_once('[') {
        out.push_str(before);
        match link
            .split_once("](")
            .and_then(|(text, url)| Some((text, url.split_once(')')?.1)))
        {
            Some((text, after)) => {
                out.push_str(text);
                rest = after;
            }
            None => {
                out.push('[');
                rest = link;
            }
        }
    }
    out.push_str(rest);
    let out = out.replace(['`'], "").replace("**", "");
    let mut chars = out.trim().chars();
    match chars.next() {
        Some(c) => c.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(title: &str, items: &[&str]) -> Group {
        Group {
            title: title.into(),
            items: items.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn a_release_keeps_its_changes_and_drops_links_scopes_and_screenshots() {
        let body = "## [8.5.0](https://x/compare/v8.4.0...v8.5.0) (2026-12-22)\r\n\r\n\r\n### ⚠ BREAKING CHANGES\r\n\r\n* the `strip` key is gone\r\n\r\n### Features\r\n\r\n* a graph under each Hop ([#144](https://x/issues/144)) ([c81bbcc](https://x/commit/c81))\r\n* **panel:** the [Panel](https://x) is the only window ([#145](https://x)) ([2bdc1c4](https://x)), closes [#9](https://x)\r\n\r\n<!-- screenshots -->\r\n## Screenshots\r\n\r\n### Panel\r\n\r\n<table>\r\n";
        assert_eq!(
            parse("8.5.0", body),
            Notes {
                version: "8.5.0".into(),
                groups: vec![
                    group("Breaking changes", &["The strip key is gone"]),
                    group(
                        "Features",
                        &["A graph under each Hop", "The Panel is the only window"]
                    ),
                ],
            }
        );
    }

    #[test]
    fn a_prerelease_drops_its_download_help() {
        let body = "Prerelease of main at c11a9bb.\n\n## Changes since [v8.4.0](https://x)\n\n### Bug Fixes\n\n* **panel:** it fits ([#1](https://x))\n\n## Download\n\n* Pick the MSI\n";
        assert_eq!(
            parse("8.5.0-prerelease.1", body).groups,
            [group("Bug Fixes", &["It fits"])]
        );
    }

    #[test]
    fn a_body_with_no_changes_has_no_groups() {
        assert!(parse("1.0.0", "Nothing user-facing yet.").groups.is_empty());
        assert!(parse("1.0.0", "").groups.is_empty());
    }

    #[test]
    fn a_lone_bracket_stays() {
        assert_eq!(plain("use a[0] and [b"), "Use a[0] and [b");
    }
}
