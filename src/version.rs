//! Version numbers: `v1.2.3`, `1.2`, `1.2.3-beta`.

use std::cmp::Ordering;

/// The numeric parts of a version. A leading `v` and any suffix after the
/// numbers (`-beta`, `+build`) are ignored.
pub fn parse(text: &str) -> Vec<u64> {
    let t = text.trim().trim_start_matches(['v', 'V']);
    let mut parts = Vec::new();
    for piece in t.split('.') {
        let digits: String = piece.chars().take_while(|c| c.is_ascii_digit()).collect();
        match digits.parse::<u64>() {
            Ok(n) => parts.push(n),
            Err(_) => break,
        }
        if digits.len() != piece.len() {
            break;
        }
    }
    parts
}

pub fn compare(a: &str, b: &str) -> Ordering {
    let (a, b) = (parse(a), parse(b));
    for i in 0..a.len().max(b.len()) {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        match x.cmp(&y) {
            Ordering::Equal => {}
            other => return other,
        }
    }
    Ordering::Equal
}

/// True when `latest` is a higher version than `installed`. An unreadable
/// version on either side never counts as an update.
pub fn is_newer(latest: &str, installed: &str) -> bool {
    !parse(latest).is_empty()
        && !parse(installed).is_empty()
        && compare(latest, installed) == Ordering::Greater
}

/// The pre-release part of a version (`1.3.0-beta.2` -> `beta.2`), without
/// build metadata. Empty for a release.
fn prerelease(text: &str) -> &str {
    let t = text.trim().trim_start_matches(['v', 'V']);
    let t = t.split('+').next().unwrap_or("");
    match t.split_once('-') {
        Some((_, pre)) => pre,
        None => "",
    }
}

/// Semantic-version order: the numbers first, then a pre-release
/// (`1.3.0-beta.1`) sorts before the release (`1.3.0`), and pre-releases are
/// compared identifier by identifier (numbers numerically). Build metadata
/// (`+abc`) is ignored.
pub fn compare_semver(a: &str, b: &str) -> Ordering {
    match compare(a, b) {
        Ordering::Equal => {}
        other => return other,
    }
    let (pa, pb) = (prerelease(a), prerelease(b));
    match (pa.is_empty(), pb.is_empty()) {
        (true, true) => return Ordering::Equal,
        (true, false) => return Ordering::Greater,
        (false, true) => return Ordering::Less,
        (false, false) => {}
    }
    let mut ia = pa.split('.');
    let mut ib = pb.split('.');
    loop {
        match (ia.next(), ib.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) => {
                let ord = match (x.parse::<u64>(), y.parse::<u64>()) {
                    (Ok(n), Ok(m)) => n.cmp(&m),
                    (Ok(_), Err(_)) => Ordering::Less,
                    (Err(_), Ok(_)) => Ordering::Greater,
                    (Err(_), Err(_)) => x.cmp(y),
                };
                if ord != Ordering::Equal {
                    return ord;
                }
            }
        }
    }
}

/// True when `candidate` is a strictly higher semantic version than
/// `current`. Unreadable versions never count.
pub fn is_newer_semver(candidate: &str, current: &str) -> bool {
    !parse(candidate).is_empty()
        && !parse(current).is_empty()
        && compare_semver(candidate, current) == Ordering::Greater
}

/// True for a pre-release version such as `1.3.0-beta.1`.
pub fn is_prerelease(text: &str) -> bool {
    !prerelease(text).is_empty()
}

/// `v1.2.3` -> `1.2.3`.
pub fn display(tag: &str) -> String {
    tag.trim().trim_start_matches(['v', 'V']).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses() {
        assert_eq!(parse("v0.1.2"), vec![0, 1, 2]);
        assert_eq!(parse("1.0"), vec![1, 0]);
        assert_eq!(parse("2.3.4-beta.1"), vec![2, 3, 4]);
        assert_eq!(parse(" V10 "), vec![10]);
        assert!(parse("latest").is_empty());
    }

    #[test]
    fn compares_numerically() {
        assert!(is_newer("v0.1.10", "0.1.9"));
        assert!(is_newer("1.0.1", "1.0.0"));
        assert!(is_newer("2.0", "1.9.9"));
        assert!(!is_newer("1.0.0", "1.0.0"));
        assert!(!is_newer("1.0", "1.0.0"));
        assert!(!is_newer("0.9.0", "1.0.0"));
        assert_eq!(compare("1.0", "1.0.0"), Ordering::Equal);
    }

    #[test]
    fn semver_order() {
        assert!(is_newer_semver("1.3.0", "1.2.0"));
        assert!(is_newer_semver("v1.3.0", "1.2.9"));
        assert!(!is_newer_semver("1.2.0", "1.2.0"));
        assert!(!is_newer_semver("1.1.9", "1.2.0"));
        // A pre-release comes before its release.
        assert!(is_newer_semver("1.3.0", "1.3.0-beta.2"));
        assert!(!is_newer_semver("1.3.0-beta.2", "1.3.0"));
        assert!(is_newer_semver("1.3.0-beta.1", "1.2.0"));
        assert!(is_newer_semver("1.3.0-beta.10", "1.3.0-beta.2"));
        assert!(is_newer_semver("1.3.0-rc.1", "1.3.0-beta.9"));
        assert!(is_newer_semver("1.3.0-beta", "1.3.0-alpha.5"));
        assert!(is_newer_semver("1.3.0-beta.1", "1.3.0-beta"));
        // Build metadata does not count.
        assert_eq!(compare_semver("1.3.0+abc", "1.3.0"), Ordering::Equal);
        assert!(!is_newer_semver("nightly", "1.0.0"));
        assert!(is_prerelease("1.3.0-beta.1"));
        assert!(!is_prerelease("v1.3.0"));
        assert!(!is_prerelease("1.3.0+build-5"));
    }

    #[test]
    fn unreadable_is_never_an_update() {
        assert!(!is_newer("nightly", "1.0.0"));
        assert!(!is_newer("1.0.0", ""));
    }
}
