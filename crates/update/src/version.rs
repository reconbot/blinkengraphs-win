/// Whether release `a` is newer than `b`. A version that doesn't parse is never newer.
pub(crate) fn newer(a: &str, b: &str) -> bool {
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

#[cfg(test)]
mod tests {
    use super::newer;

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
}
