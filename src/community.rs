//! "Other free apps": free software by other people that ForgeDock can
//! fetch from its official source. The list is `catalog-community.json`,
//! kept apart from the Forge catalogue and checked just as strictly.
//!
//! Where an app comes from is fixed per entry:
//! - `github_release`: the latest release of the entry's own GitHub
//!   repository; downloads may only start at that repository's release files
//!   and only be redirected to GitHub's download hosts.
//! - `direct`: the publisher's own site (`hosts`). The version comes from the
//!   publisher's version file; the file may be served by a mirror after a
//!   redirect, so a SHA-256 published on the official host is required.
//! - `winget`: Microsoft's package manager, only when it is on the PC.
//!
//! Nothing here runs a program by itself: the caller asks the user first and
//! hands the resulting [`Launch`] to a [`Runner`].

use crate::actions::Launch;
use crate::catalog::{glob_match, parse_hex};
use crate::github::{self, ApiError, Release};
use crate::installed::{split_command, RegEntry};
use crate::net::{self, Http, NetError};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64};

/// Where the published list lives.
pub const CATALOG_URL: &str =
    "https://raw.githubusercontent.com/zheerkhalid/forgedock/main/catalog-community.json";

/// The list as it was when this build was made (the offline fallback).
pub const EMBEDDED_CATALOG: &str = include_str!("../catalog-community.json");

/// The words shown above the section.
pub const BANNER: &str = "These apps are made by other people. ForgeDock downloads them from \
their official sources; Zheer Khalid doesn't develop or check their code.";

/// Official icons of some of the apps, small PNGs kept in this repository
/// (`assets/community-icons`), used only as that app's listing icon.
pub fn embedded_icon(id: &str) -> Option<&'static [u8]> {
    macro_rules! icons {
        ($($name:literal),*) => {
            match id {
                $($name => Some(&include_bytes!(concat!("../assets/community-icons/", $name, ".png"))[..]),)*
                _ => None,
            }
        };
    }
    icons!(
        "firefox",
        "sumatrapdf",
        "7zip",
        "qbittorrent",
        "everything",
        "obs-studio",
        "powertoys"
    )
}

/// The file a portable copy's facts are kept in, inside its folder.
pub const PORTABLE_MANIFEST: &str = "forgedock-portable.json";

/// Largest download accepted when the source does not announce a size.
const UNKNOWN_SIZE_CAP: u64 = 4 << 30;

// ---------------------------------------------------------------------------
// The catalogue
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Install {
    GithubRelease {
        /// File name pattern of the x64 installer (`*` matches anything).
        #[serde(default)]
        setup: String,
        /// File name pattern of the x64 portable ZIP.
        #[serde(default)]
        portable: String,
        /// Files matching this pattern are never picked (another build
        /// variant whose name also matches `setup`).
        #[serde(default)]
        exclude: String,
        /// Unattended-install switches the publisher documents; offered as
        /// "Quick install" only when not empty.
        #[serde(default)]
        quick_args: String,
    },
    Direct {
        /// The publisher's hosts; every address below must be on one of them.
        hosts: Vec<String>,
        /// Where the latest version is read: by default the first line of
        /// this file; see `version_pick`.
        version_url: String,
        /// How the version is read from `version_url`: empty for the first
        /// line, `json:KEY` for a string in a JSON object, or
        /// `between:PREFIX|SUFFIX` for the highest plain version found
        /// between those two strings (a download page's links).
        #[serde(default)]
        version_pick: String,
        /// `{version}` is replaced by the latest version.
        #[serde(default)]
        setup_url: String,
        #[serde(default)]
        portable_url: String,
        /// The installer's file name on disk, when the address does not end
        /// in one (`{version}` replaced).
        #[serde(default)]
        setup_name: String,
        /// Appended to a file's address to get its published SHA-256.
        #[serde(default)]
        checksum_suffix: String,
        /// Or: a list of SHA-256 sums on the publisher's host
        /// (`{version}` replaced), holding a line for each file.
        #[serde(default)]
        checksum_url: String,
        /// The installer's name in that list, when it differs from the file
        /// name (`{version}` replaced).
        #[serde(default)]
        checksum_name: String,
        #[serde(default)]
        quick_args: String,
    },
    /// Only through winget.
    Winget,
    /// No Windows download is known: open the project page.
    #[default]
    None,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Detect {
    /// Exact name of the uninstall registry key, when it is fixed.
    pub key: String,
    /// The start of DisplayName.
    pub display_name: String,
    /// Part of the Publisher value; required for a match by name.
    pub publisher: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub homepage: String,
    /// Where the source code is.
    #[serde(default)]
    pub source: String,
    /// `owner/name` of the official GitHub repository (or official mirror).
    #[serde(default)]
    pub repo: String,
    #[serde(default)]
    pub licence: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub description: String,
    /// A caution in the makers' own words, e.g. "early alpha".
    #[serde(default)]
    pub note: String,
    /// An image in the entry's own repository; empty for a drawn tile.
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub accent: String,
    /// The program's file name, to open it after installing.
    #[serde(default)]
    pub exe: String,
    /// The Authenticode signer the publisher uses; empty when they do not sign.
    #[serde(default)]
    pub signer: String,
    #[serde(default)]
    pub install: Install,
    /// winget package id, as a fallback way to install.
    #[serde(default)]
    pub winget: String,
    #[serde(default)]
    pub detect: Detect,
    /// The publisher's page that documents `quick_args`.
    #[serde(default)]
    pub quiet_doc: String,
    /// File name pattern of the registered uninstaller when it is not an
    /// `unins*.exe` (Firefox's `helper.exe`, SumatraPDF's own program).
    #[serde(default)]
    pub uninstall_exe: String,
    /// The quiet switch of the uninstaller, as the publisher documents it
    /// (shown for information; the uninstaller runs with its window).
    #[serde(default)]
    pub uninstall_quiet: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Catalog {
    pub schema: u32,
    pub apps: Vec<Entry>,
}

fn safe_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
        && !s.starts_with('.')
}

fn safe_args(s: &str) -> bool {
    s.len() <= 80
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '/' | '-' | '=' | '_' | '.'))
}

/// A query of plain `key=value` pairs (`?product=firefox-latest-ssl&os=win64`).
fn plain_query(query: &str) -> bool {
    !query.is_empty()
        && query.len() <= 200
        && query.split('&').all(|kv| {
            matches!(kv.split_once('='), Some((k, v)) if !k.is_empty() && !v.is_empty())
                && kv
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '=' | '.' | '-' | '_'))
        })
}

fn plain_path(path: &str) -> bool {
    // A page address may end in one `/` (`https://www.voidtools.com/downloads/`).
    let path = path
        .strip_suffix('/')
        .filter(|p| !p.ends_with('/'))
        .unwrap_or(path);
    !path.contains(['?', '#', '%', '\\'])
        && path
            .trim_start_matches('/')
            .split('/')
            .all(|s| !s.is_empty() && s != "." && s != "..")
}

impl Catalog {
    /// Parses and checks the list. Anything ForgeDock cannot handle safely
    /// makes the whole file invalid, so a damaged download falls back to the
    /// saved or built-in copy.
    pub fn parse(text: &str) -> Result<Catalog, String> {
        let cat: Catalog = serde_json::from_str(text).map_err(|e| e.to_string())?;
        if cat.schema != 1 {
            return Err(format!("unsupported list version {}", cat.schema));
        }
        if cat.apps.is_empty() {
            return Err("the list is empty".into());
        }
        let mut seen = std::collections::HashSet::new();
        for e in &cat.apps {
            if !seen.insert(e.id.as_str()) {
                return Err(format!("duplicate id {}", e.id));
            }
            e.check().map_err(|why| format!("{}: {why}", e.id))?;
        }
        Ok(cat)
    }

    pub fn embedded() -> Catalog {
        Catalog::parse(EMBEDDED_CATALOG).expect("the built-in list is valid")
    }

    pub fn categories(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for e in &self.apps {
            if !e.category.is_empty() && !out.contains(&e.category) {
                out.push(e.category.clone());
            }
        }
        out.sort();
        out
    }

    pub fn get(&self, id: &str) -> Option<&Entry> {
        self.apps.iter().find(|e| e.id == id)
    }
}

impl Entry {
    fn check(&self) -> Result<(), String> {
        if !safe_name(&self.id) || self.name.trim().is_empty() {
            return Err("bad id or name".into());
        }
        for url in [&self.homepage, &self.source] {
            if !url.is_empty() && net::parse_https(url).is_none() {
                return Err(format!("not an HTTPS address: {url}"));
            }
        }
        if !self.repo.is_empty() && self.repo_parts().is_none() {
            return Err("repo must be owner/name".into());
        }
        if !self.icon.is_empty() && !self.icon_allowed(&self.icon) {
            return Err("the icon must be a file in the app's own repository".into());
        }
        if !self.exe.is_empty() && !simple_exe(&self.exe) {
            return Err("exe must be a plain .exe file name".into());
        }
        if !self.winget.is_empty() && !winget_id_ok(&self.winget) {
            return Err("bad winget id".into());
        }
        if !self.detect.key.is_empty() && self.detect.key.contains(['\\', '/']) {
            return Err("bad registry key name".into());
        }
        if !self.quiet_doc.is_empty() && net::parse_https(&self.quiet_doc).is_none() {
            return Err("quiet_doc must be an HTTPS address".into());
        }
        if !self.uninstall_exe.is_empty()
            && (!simple_exe(&self.uninstall_exe.replace('*', "x"))
                || self.uninstall_exe.eq_ignore_ascii_case("*.exe"))
        {
            return Err("bad uninstall_exe".into());
        }
        if !safe_args(&self.uninstall_quiet) {
            return Err("bad uninstall_quiet".into());
        }
        match &self.install {
            Install::GithubRelease {
                setup,
                portable,
                exclude,
                quick_args,
            } => {
                if self.repo_parts().is_none() {
                    return Err("a GitHub source needs repo".into());
                }
                if setup.is_empty() && portable.is_empty() {
                    return Err("no file pattern".into());
                }
                for p in [setup, portable, exclude] {
                    if p.contains(['/', '\\', ':']) {
                        return Err("bad file pattern".into());
                    }
                }
                if !safe_args(quick_args) {
                    return Err("bad quick_args".into());
                }
            }
            Install::Direct {
                hosts,
                version_url,
                version_pick,
                setup_url,
                portable_url,
                setup_name,
                checksum_suffix,
                checksum_url,
                checksum_name,
                quick_args,
            } => {
                // Every file is vouched for by a SHA-256 the publisher
                // publishes, or (for publishers who publish none) by their
                // Authenticode signature, which is then required.
                let has_sum = !checksum_suffix.is_empty() || !checksum_url.is_empty();
                if hosts.is_empty() || (!has_sum && self.signer.trim().is_empty()) {
                    return Err("a direct source needs hosts and a checksum".into());
                }
                if !checksum_suffix.is_empty()
                    && (!checksum_suffix.starts_with('.') || !safe_name(&checksum_suffix[1..]))
                {
                    return Err("bad checksum_suffix".into());
                }
                if !has_sum && !portable_url.is_empty() {
                    return Err("a portable ZIP needs a published checksum".into());
                }
                if setup_url.is_empty() && portable_url.is_empty() {
                    return Err("no download address".into());
                }
                if !version_pick_ok(version_pick) {
                    return Err("bad version_pick".into());
                }
                if !setup_name.is_empty()
                    && !simple_file_name(&setup_name.replace("{version}", "1.0.0"))
                {
                    return Err("bad setup_name".into());
                }
                if setup_name.is_empty()
                    && !setup_url.is_empty()
                    && !simple_file_name(&last_segment(&setup_url.replace("{version}", "1.0.0")))
                {
                    return Err(
                        "the setup address does not end in a file name; give setup_name".into(),
                    );
                }
                if checksum_name.len() > 120 || checksum_name.contains(['\n', '\r']) {
                    return Err("bad checksum_name".into());
                }
                for url in [version_url, setup_url, portable_url, checksum_url] {
                    if url.is_empty() && url != version_url {
                        continue;
                    }
                    let sample = url.replace("{version}", "1.0.0");
                    if !self.on_official_host(&sample) {
                        return Err(format!("{url} is not on the publisher's hosts"));
                    }
                }
                if !safe_args(quick_args) {
                    return Err("bad quick_args".into());
                }
            }
            Install::Winget => {
                if self.winget.is_empty() {
                    return Err("winget source without a winget id".into());
                }
            }
            Install::None => {}
        }
        Ok(())
    }

    /// `(owner, name)` of the repository.
    pub fn repo_parts(&self) -> Option<(&str, &str)> {
        let (owner, name) = self.repo.split_once('/')?;
        (safe_name(owner) && safe_name(name)).then_some((owner, name))
    }

    /// An icon address is accepted only inside the entry's own repository
    /// on raw.githubusercontent.com: the logo is shown as its owner serves it.
    pub fn icon_allowed(&self, url: &str) -> bool {
        let Some((owner, name)) = self.repo_parts() else {
            return false;
        };
        let Some((host, path)) = net::parse_https(url) else {
            return false;
        };
        let segs: Vec<&str> = path.trim_start_matches('/').split('/').collect();
        host == "raw.githubusercontent.com"
            && plain_path(&path)
            && segs.len() >= 4
            && segs[0].eq_ignore_ascii_case(owner)
            && segs[1].eq_ignore_ascii_case(name)
    }

    /// For `direct` sources: HTTPS on one of the publisher's hosts.
    pub fn on_official_host(&self, url: &str) -> bool {
        let Install::Direct { hosts, .. } = &self.install else {
            return false;
        };
        match net::parse_https(url) {
            Some((host, path)) => {
                let (path, query) = match path.split_once('?') {
                    Some((p, q)) => (p.to_string(), Some(q.to_string())),
                    None => (path, None),
                };
                let path_ok = path == "/" && query.is_some() || plain_path(&path);
                path_ok
                    && query.as_deref().is_none_or(plain_query)
                    && hosts.iter().any(|h| h.eq_ignore_ascii_case(&host))
            }
            None => false,
        }
    }

    pub fn quick_args(&self) -> &str {
        match &self.install {
            Install::GithubRelease { quick_args, .. } | Install::Direct { quick_args, .. } => {
                quick_args.trim()
            }
            _ => "",
        }
    }

    /// Where the files come from, in words.
    pub fn source_label(&self) -> String {
        match &self.install {
            Install::GithubRelease { .. } => format!("GitHub releases of {}", self.repo),
            Install::Direct { hosts, .. } => hosts
                .iter()
                .find(|h| h.starts_with("download"))
                .or(hosts.first())
                .cloned()
                .unwrap_or_default(),
            Install::Winget => format!("winget ({})", self.winget),
            Install::None => "the project page".to_string(),
        }
    }

    /// The addresses ForgeDock may open in the browser for this entry.
    pub fn pages(&self) -> Vec<String> {
        let mut out = Vec::new();
        for url in [&self.homepage, &self.source, &self.quiet_doc] {
            if !url.is_empty() {
                out.push(url.clone());
            }
        }
        if let Some((o, n)) = self.repo_parts() {
            out.push(format!("https://github.com/{o}/{n}"));
            out.push(format!("https://github.com/{o}/{n}/releases/latest"));
        }
        out
    }

    /// "Open source" or "Freeware", for the badge in the list.
    pub fn licence_badge(&self) -> &'static str {
        let l = self.licence.trim().to_ascii_lowercase();
        if l.is_empty() || l.starts_with("freeware") || l.starts_with("proprietary") {
            "Freeware"
        } else {
            "Open source"
        }
    }

    pub fn accent(&self) -> [u8; 3] {
        parse_hex(&self.accent).unwrap_or([0x55, 0x60, 0x75])
    }

    /// Search over name, author, category and description.
    pub fn matches_query(&self, query: &str) -> bool {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return true;
        }
        let hay = format!(
            "{} {} {} {} {}",
            self.name, self.author, self.category, self.description, self.licence
        )
        .to_lowercase();
        q.split_whitespace().all(|w| hay.contains(w))
    }
}

fn simple_exe(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".exe")
        && name.len() <= 64
        && !name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|'])
        && !name.starts_with('.')
}

fn version_pick_ok(pick: &str) -> bool {
    if pick.is_empty() {
        return true;
    }
    if let Some(key) = pick.strip_prefix("json:") {
        return safe_name(key);
    }
    if let Some(rest) = pick.strip_prefix("between:") {
        return matches!(rest.split_once('|'), Some((a, b)) if !a.is_empty() && !b.is_empty() && rest.len() <= 120);
    }
    false
}

/// The last part of an address's path.
fn last_segment(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or("");
    path.rsplit('/').next().unwrap_or("").to_string()
}

fn winget_id_ok(id: &str) -> bool {
    id.len() <= 100
        && id.contains('.')
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'))
}

// ---------------------------------------------------------------------------
// The latest version
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileInfo {
    pub name: String,
    pub url: String,
    /// Announced size, when known before downloading.
    pub size: Option<u64>,
    /// Lower-case hex SHA-256 published by the source.
    pub sha256: Option<String>,
    /// Who published the checksum, for the confirmation dialog.
    pub checksum_from: String,
}

impl FileInfo {
    pub fn is_msi(&self) -> bool {
        self.name.to_ascii_lowercase().ends_with(".msi")
    }
    pub fn is_zip(&self) -> bool {
        self.name.to_ascii_lowercase().ends_with(".zip")
    }
    pub fn host(&self) -> String {
        net::parse_https(&self.url)
            .map(|(h, _)| h)
            .unwrap_or_default()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Latest {
    pub version: String,
    /// `YYYY-MM-DD...`, when known.
    pub published: String,
    pub notes: String,
    pub page: String,
    pub setup: Option<FileInfo>,
    pub portable: Option<FileInfo>,
}

impl Latest {
    pub fn date(&self) -> String {
        github::format_date(&self.published)
    }
}

fn simple_file_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 120
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'))
}

/// The entry's files in a GitHub release.
pub fn from_release(e: &Entry, rel: &Release) -> Latest {
    let (setup, portable, exclude) = match &e.install {
        Install::GithubRelease {
            setup,
            portable,
            exclude,
            ..
        } => (setup.as_str(), portable.as_str(), exclude.as_str()),
        _ => ("", "", ""),
    };
    let pick = |pattern: &str| {
        if pattern.is_empty() {
            return None;
        }
        rel.assets
            .iter()
            .filter(|a| exclude.is_empty() || !glob_match(exclude, &a.name))
            .find(|a| glob_match(pattern, &a.name))
            .map(|a| FileInfo {
                name: a.name.clone(),
                url: a.url.clone(),
                size: Some(a.size),
                sha256: a.sha256.clone(),
                checksum_from: if a.sha256.is_some() {
                    "GitHub".into()
                } else {
                    String::new()
                },
            })
    };
    Latest {
        version: rel.version(),
        published: rel.published.clone(),
        notes: rel.notes.clone(),
        page: rel.page.clone(),
        setup: pick(setup),
        portable: pick(portable),
    }
}

/// A version as publishers write it: digits first, then digits, letters,
/// dots and dashes.
pub fn plausible_version(v: &str) -> bool {
    v.len() <= 32
        && v.starts_with(|c: char| c.is_ascii_digit())
        && v.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
}

/// A version file: the version on the first line; the lines after the
/// download address (if any) are the release notes.
pub fn parse_version_file(text: &str) -> Option<(String, String)> {
    let mut lines = text.lines().map(str::trim);
    let version = lines.next()?.to_string();
    if !plausible_version(&version) {
        return None;
    }
    let rest: Vec<&str> = lines
        .filter(|l| !l.is_empty() && !l.contains("://"))
        .collect();
    Some((version, rest.join("\n")))
}

/// The version in a publisher's version source, read as `pick` says (see
/// `Install::Direct::version_pick`).
pub fn pick_version(text: &str, pick: &str) -> Option<String> {
    if pick.is_empty() {
        return parse_version_file(text).map(|(v, _)| v);
    }
    if let Some(key) = pick.strip_prefix("json:") {
        let v: serde_json::Value = serde_json::from_str(text).ok()?;
        let s = v.get(key)?.as_str()?.trim().to_string();
        return plausible_version(&s).then_some(s);
    }
    let (prefix, suffix) = pick.strip_prefix("between:")?.split_once('|')?;
    let mut best: Option<String> = None;
    let mut rest = text;
    while let Some(i) = rest.find(prefix) {
        rest = &rest[i + prefix.len()..];
        let Some(end) = rest.find(suffix) else { break };
        let v = &rest[..end];
        // Only plain stable versions: digits and dots (no "1.5.0.1424b").
        let plain = !v.is_empty()
            && v.len() <= 32
            && v.starts_with(|c: char| c.is_ascii_digit())
            && v.chars().all(|c| c.is_ascii_digit() || c == '.');
        if plain
            && best
                .as_deref()
                .is_none_or(|b| crate::version::is_newer(v, b))
        {
            best = Some(v.to_string());
        }
    }
    best
}

/// `<hex>  <file name>` (or a bare hex): the checksum of `file`. The name
/// may contain spaces (`win64/en-US/Firefox Setup 1.0.exe`).
pub fn parse_checksum(text: &str, file: &str) -> Option<String> {
    for line in text.lines() {
        let line = line.trim();
        let (hash, named) = match line.split_once(char::is_whitespace) {
            Some((h, rest)) => (h, Some(rest.trim().trim_start_matches('*'))),
            None => (line, None),
        };
        let hex_ok = hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit());
        if hex_ok && named.is_none_or(|n| n.eq_ignore_ascii_case(file)) {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

fn net_to_api(e: NetError) -> ApiError {
    match e {
        NetError::Unreachable(m) => ApiError::Offline(m),
        other => ApiError::BadAnswer(other.to_string()),
    }
}

/// Asks the entry's source for its latest version and files.
pub fn fetch_latest(http: &dyn Http, e: &Entry) -> Result<Latest, ApiError> {
    match &e.install {
        Install::GithubRelease { .. } => {
            let (owner, name) = e.repo_parts().ok_or(ApiError::NoRelease)?;
            let rel = github::fetch_latest_of(http, owner, name)?;
            Ok(from_release(e, &rel))
        }
        Install::Direct {
            version_url,
            version_pick,
            setup_url,
            portable_url,
            setup_name,
            checksum_suffix,
            checksum_url,
            checksum_name,
            ..
        } => {
            let official = |u: &str| e.on_official_host(u);
            let resp =
                net::get_with(http, version_url, &[], 1 << 20, &official).map_err(net_to_api)?;
            if resp.status != 200 {
                return Err(ApiError::Http(resp.status));
            }
            let text = String::from_utf8_lossy(&resp.body);
            let version = pick_version(&text, version_pick)
                .ok_or_else(|| ApiError::BadAnswer("no version in the version file".into()))?;
            let notes = if version_pick.is_empty() {
                parse_version_file(&text)
                    .map(|(_, n)| n)
                    .unwrap_or_default()
            } else {
                String::new()
            };
            // A published list of sums is fetched once for both files.
            let sums: Option<String> = (!checksum_url.is_empty())
                .then(|| checksum_url.replace("{version}", &version))
                .and_then(|u| net::get_with(http, &u, &[], 1 << 20, &official).ok())
                .filter(|r| r.status == 200)
                .map(|r| String::from_utf8_lossy(&r.body).to_string());
            let file = |template: &str, local_name: &str| -> Option<FileInfo> {
                if template.is_empty() {
                    return None;
                }
                let url = template.replace("{version}", &version);
                if !official(&url) {
                    return None;
                }
                let name = if local_name.is_empty() {
                    last_segment(&url)
                } else {
                    local_name.replace("{version}", &version)
                };
                if !simple_file_name(&name) {
                    return None;
                }
                // The checksum must come from the official host itself.
                let (sha256, sum_url) = if !checksum_url.is_empty() {
                    // The installer may be listed under another name.
                    let listed = if template == setup_url && !checksum_name.is_empty() {
                        checksum_name.replace("{version}", &version)
                    } else {
                        name.clone()
                    };
                    (
                        sums.as_deref().and_then(|t| parse_checksum(t, &listed)),
                        checksum_url.replace("{version}", &version),
                    )
                } else if !checksum_suffix.is_empty() {
                    let sum_url = format!("{url}{checksum_suffix}");
                    let sha = net::get_with(http, &sum_url, &[], 16 << 10, &official)
                        .ok()
                        .filter(|r| r.status == 200)
                        .and_then(|r| parse_checksum(&String::from_utf8_lossy(&r.body), &name));
                    (sha, sum_url)
                } else {
                    (None, String::new())
                };
                let size = net::head_length(http, &url, &official, &any_https)
                    .ok()
                    .flatten();
                let from = net::parse_https(&sum_url)
                    .map(|(h, _)| h)
                    .unwrap_or_default();
                Some(FileInfo {
                    checksum_from: if sha256.is_some() {
                        from
                    } else {
                        String::new()
                    },
                    name,
                    url,
                    size,
                    sha256,
                })
            };
            Ok(Latest {
                page: if e.homepage.is_empty() {
                    version_url.clone()
                } else {
                    e.homepage.clone()
                },
                setup: file(setup_url, setup_name),
                portable: file(portable_url, ""),
                version,
                published: String::new(),
                notes,
            })
        }
        Install::Winget | Install::None => Err(ApiError::NoRelease),
    }
}

fn any_https(url: &str) -> bool {
    net::parse_https(url).is_some()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cached {
    pub fetched_at: u64,
    pub latest: Latest,
}

fn cache_file(cache_dir: &Path, id: &str) -> PathBuf {
    cache_dir.join("community").join(format!("{id}.json"))
}

pub fn load_cached(cache_dir: &Path, id: &str) -> Option<Cached> {
    let text = std::fs::read_to_string(cache_file(cache_dir, id)).ok()?;
    serde_json::from_str(&text).ok()
}

pub fn store_cached(cache_dir: &Path, id: &str, cached: &Cached) {
    let file = cache_file(cache_dir, id);
    if let Some(parent) = file.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string(cached) {
        let _ = std::fs::write(file, json);
    }
}

// ---------------------------------------------------------------------------
// Downloading and checking
// ---------------------------------------------------------------------------

/// Downloads `file` of entry `e` into `dir` under the entry's address rules,
/// then checks size and SHA-256. A file that fails a check is deleted.
pub fn download(
    http: &dyn Http,
    e: &Entry,
    file: &FileInfo,
    dir: &Path,
    progress: &AtomicU64,
    cancel: &AtomicBool,
) -> Result<PathBuf, String> {
    if !simple_file_name(&file.name) {
        return Err("The file has an unexpected name.".into());
    }
    let first_ok: Box<dyn Fn(&str) -> bool> = match &e.install {
        Install::GithubRelease { .. } => {
            let (owner, name) = e.repo_parts().ok_or("No repository is known.")?;
            let (owner, name) = (owner.to_string(), name.to_string());
            Box::new(move |u| net::is_release_asset_url_of(u, &owner, Some(&name)))
        }
        Install::Direct {
            checksum_suffix,
            checksum_url,
            ..
        } => {
            let publishes_sums = !checksum_suffix.is_empty() || !checksum_url.is_empty();
            // A publisher that publishes no checksum must sign its installer;
            // the signature is then checked before anything runs.
            let signed_instead = !publishes_sums && !e.signer.trim().is_empty() && !file.is_zip();
            if file.sha256.is_none() && !signed_instead {
                return Err(
                    "The publisher's checksum for this file could not be loaded, so it is not \
                     downloaded. Press Refresh and try again."
                        .into(),
                );
            }
            Box::new(|u| e.on_official_host(u))
        }
        _ => return Err("This app has no download ForgeDock can fetch.".into()),
    };
    let redirect_ok: Box<dyn Fn(&str) -> bool> = match &e.install {
        Install::GithubRelease { .. } => {
            Box::new(|u| net::is_github_download_host(u) || first_ok(u))
        }
        // Publishers' download hosts hand over to mirrors; the SHA-256 from
        // the official host is what vouches for the file. Without one, every
        // hop must stay on the publisher's own hosts.
        _ if file.sha256.is_some() => Box::new(any_https),
        _ => Box::new(|u| e.on_official_host(u)),
    };
    let dest = dir.join(&file.name);
    let cap = file
        .size
        .map(|s| s.saturating_add(1024))
        .unwrap_or(UNKNOWN_SIZE_CAP);
    let got = net::download_retrying(
        http,
        &file.url,
        &*first_ok,
        &*redirect_ok,
        &dest,
        cap,
        file.size,
        progress,
        cancel,
        std::time::Duration::from_secs(2),
    )
    .map_err(|e| e.to_string())?;
    let fail = |msg: String| {
        let _ = std::fs::remove_file(&dest);
        Err(msg)
    };
    if let Some(size) = file.size {
        if got.size != size {
            return fail(format!(
                "The download is incomplete or altered: {} bytes arrived, {size} were expected. It was deleted.",
                got.size
            ));
        }
    }
    if let Some(want) = &file.sha256 {
        if !want.eq_ignore_ascii_case(&got.sha256) {
            return fail(
                "The download does not match the checksum its publisher published. It was deleted."
                    .into(),
            );
        }
    }
    Ok(dest)
}

/// Starts programs. The real one goes through the Windows shell; tests use
/// a fake that only records what it was asked to start.
pub trait Runner {
    fn run(&self, launch: &Launch) -> Result<(), String>;
}

pub struct ShellRunner;

impl Runner for ShellRunner {
    fn run(&self, launch: &Launch) -> Result<(), String> {
        crate::actions::run_program(launch)
    }
}

fn system_dir() -> PathBuf {
    let root = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("C:\\Windows"));
    root.join("System32")
}

/// The command that opens a downloaded installer. Without `quick` the
/// publisher's installer runs normally, with all its pages; `quick` adds the
/// switches the publisher documents (and is refused when there are none).
pub fn installer_launch(e: &Entry, path: &Path, quick: bool) -> Result<Launch, String> {
    let shown = path.display().to_string();
    if !path.is_absolute() || shown.contains('"') {
        return Err(format!("Not an installer: {shown}"));
    }
    let quick_args = e.quick_args();
    if quick && quick_args.is_empty() {
        return Err(format!("{} has no documented quick install.", e.name));
    }
    let lower = shown.to_ascii_lowercase();
    if lower.ends_with(".msi") {
        let mut params = format!("/i \"{shown}\"");
        if quick {
            params.push(' ');
            params.push_str(quick_args);
        }
        Ok(Launch {
            file: system_dir().join("msiexec.exe").display().to_string(),
            params,
        })
    } else if lower.ends_with(".exe") {
        Ok(Launch {
            file: shown,
            params: if quick {
                quick_args.to_string()
            } else {
                String::new()
            },
        })
    } else {
        Err(format!("Not an installer: {shown}"))
    }
}

/// `%LOCALAPPDATA%\Microsoft\WindowsApps\winget.exe`, when winget is there.
pub fn winget_path() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")?;
    let p = PathBuf::from(local)
        .join("Microsoft")
        .join("WindowsApps")
        .join("winget.exe");
    // An app execution alias: a reparse point, so is_file() is not enough.
    std::fs::symlink_metadata(&p).is_ok().then_some(p)
}

/// The winget command for an entry. It runs in its own console window, shows
/// the installer's own pages (`--interactive`) and asks before accepting
/// anything.
pub fn winget_launch(winget: &Path, e: &Entry) -> Result<Launch, String> {
    if e.winget.is_empty() || !winget_id_ok(&e.winget) {
        return Err(format!("{} is not available through winget.", e.name));
    }
    Ok(Launch {
        file: winget.display().to_string(),
        params: format!(
            "install --id {} --exact --source winget --interactive",
            e.winget
        ),
    })
}

// ---------------------------------------------------------------------------
// Portable copies
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortableManifest {
    pub id: String,
    pub version: String,
    /// The program, relative to the folder.
    pub exe: String,
}

/// `%LOCALAPPDATA%\ForgeDock\apps\<id>`.
pub fn portable_dir(apps_root: &Path, id: &str) -> PathBuf {
    apps_root.join(id)
}

/// Extracts a portable ZIP into `apps_root\<id>`, replacing an older copy
/// only once the new one is complete. Entries that would land outside the
/// folder are refused. Returns the program's path.
pub fn extract_portable(
    zip_path: &Path,
    apps_root: &Path,
    e: &Entry,
    version: &str,
) -> Result<PathBuf, String> {
    let io = |what: &str, err: std::io::Error| format!("{what}: {err}");
    let file = std::fs::File::open(zip_path).map_err(|err| io("Could not open the ZIP", err))?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|err| format!("Not a readable ZIP: {err}"))?;
    if archive.len() > 200_000 {
        return Err("The ZIP holds too many files.".into());
    }
    let target = portable_dir(apps_root, &e.id);
    let staging = apps_root.join(format!("{}.new", e.id));
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging).map_err(|err| io("Could not create the folder", err))?;
    let result = (|| {
        let mut total: u64 = 0;
        for i in 0..archive.len() {
            let mut entry = archive
                .by_index(i)
                .map_err(|err| format!("Damaged ZIP: {err}"))?;
            let Some(rel) = entry.enclosed_name() else {
                return Err(format!(
                    "The ZIP holds a file that would land outside its folder ({}). Nothing was kept.",
                    entry.name().map(|n| n.to_string()).unwrap_or_default()
                ));
            };
            let out = staging.join(rel);
            if entry.is_dir() {
                std::fs::create_dir_all(&out)
                    .map_err(|err| io("Could not create a folder", err))?;
                continue;
            }
            total = total.saturating_add(entry.size());
            if total > 16 << 30 {
                return Err("The ZIP unpacks to more than 16 GB.".into());
            }
            if let Some(parent) = out.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|err| io("Could not create a folder", err))?;
            }
            let mut f =
                std::fs::File::create(&out).map_err(|err| io("Could not write a file", err))?;
            std::io::copy(&mut entry, &mut f).map_err(|err| io("Could not unpack", err))?;
        }
        let exe = find_exe(&staging, &e.exe, 4)
            .ok_or_else(|| format!("{} was not found in the ZIP.", e.exe))?;
        let rel = exe
            .strip_prefix(&staging)
            .map_err(|_| "unexpected layout".to_string())?
            .to_string_lossy()
            .to_string();
        let manifest = PortableManifest {
            id: e.id.clone(),
            version: version.to_string(),
            exe: rel.clone(),
        };
        let json = serde_json::to_string_pretty(&manifest).map_err(|err| err.to_string())?;
        std::fs::write(staging.join(PORTABLE_MANIFEST), json)
            .map_err(|err| io("Could not write the manifest", err))?;
        Ok(rel)
    })();
    match result {
        Ok(rel) => {
            // The older copy is moved aside whole or not at all, so one that
            // is running is never left half deleted.
            let older = apps_root.join(format!("{}.old", e.id));
            let moved = set_aside(&target, &older)
                .map_err(|err| io("Could not replace the older copy (is it running?)", err))
                .and_then(|()| {
                    std::fs::rename(&staging, &target).map_err(|err| {
                        let _ = std::fs::rename(&older, &target);
                        io("Could not move the new copy in place", err)
                    })
                });
            if let Err(err) = moved {
                let _ = std::fs::remove_dir_all(&staging);
                return Err(err);
            }
            let _ = std::fs::remove_dir_all(&older);
            Ok(target.join(rel))
        }
        Err(err) => {
            let _ = std::fs::remove_dir_all(&staging);
            Err(err)
        }
    }
}

/// Renames `dir` (when there is one) to `aside`, clearing an earlier `aside`.
/// Windows refuses while a program in it is running or a file is open.
fn set_aside(dir: &Path, aside: &Path) -> std::io::Result<()> {
    if !dir.exists() {
        return Ok(());
    }
    if aside.exists() {
        std::fs::remove_dir_all(aside)?;
    }
    std::fs::rename(dir, aside)
}

/// The first file named `exe` (any case), breadth first, at most `depth`
/// folders down.
fn find_exe(dir: &Path, exe: &str, depth: usize) -> Option<PathBuf> {
    if exe.is_empty() {
        return None;
    }
    let mut level = vec![dir.to_path_buf()];
    for _ in 0..=depth {
        let mut next = Vec::new();
        for d in &level {
            let Ok(read) = std::fs::read_dir(d) else {
                continue;
            };
            let mut entries: Vec<_> = read.flatten().collect();
            entries.sort_by_key(|e| e.file_name());
            for entry in entries {
                let path = entry.path();
                if path.is_dir() {
                    next.push(path);
                } else if entry
                    .file_name()
                    .to_string_lossy()
                    .eq_ignore_ascii_case(exe)
                {
                    return Some(path);
                }
            }
        }
        level = next;
    }
    None
}

/// A portable copy ForgeDock unpacked earlier: its manifest and program.
pub fn read_portable(apps_root: &Path, id: &str) -> Option<(PortableManifest, PathBuf)> {
    let dir = portable_dir(apps_root, id);
    let text = std::fs::read_to_string(dir.join(PORTABLE_MANIFEST)).ok()?;
    let m: PortableManifest = serde_json::from_str(&text).ok()?;
    let rel = Path::new(&m.exe);
    if m.id != id
        || rel.is_absolute()
        || rel
            .components()
            .any(|c| !matches!(c, std::path::Component::Normal(_)))
    {
        return None;
    }
    let exe = dir.join(rel);
    exe.is_file().then_some((m, exe))
}

/// Deletes a portable copy's folder (and its Start-menu shortcut).
pub fn remove_portable(apps_root: &Path, e: &Entry, shortcut: Option<&Path>) -> Result<(), String> {
    let dir = portable_dir(apps_root, &e.id);
    if !dir.join(PORTABLE_MANIFEST).is_file() {
        return Err("This folder was not made by ForgeDock; it is left alone.".into());
    }
    let aside = apps_root.join(format!("{}.old", e.id));
    set_aside(&dir, &aside)
        .map_err(|err| format!("Could not delete {} (is it running?): {err}", dir.display()))?;
    let _ = std::fs::remove_dir_all(&aside);
    if let Some(lnk) = shortcut {
        let _ = std::fs::remove_file(lnk);
    }
    Ok(())
}

/// `...\Start Menu\Programs\ForgeDock apps\<Name>.lnk`.
pub fn shortcut_path(e: &Entry) -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    let name: String = e
        .name
        .chars()
        .filter(|c| !matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        .collect();
    Some(
        PathBuf::from(appdata)
            .join("Microsoft\\Windows\\Start Menu\\Programs\\ForgeDock apps")
            .join(format!("{}.lnk", name.trim())),
    )
}

/// Creates a shortcut at `lnk` to `target`.
pub fn create_shortcut(lnk: &Path, target: &Path, description: &str) -> Result<(), String> {
    use windows::core::{Interface, HSTRING};
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    if let Some(parent) = lnk.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    // SAFETY: plain COM calls on this thread; every string outlives its call.
    unsafe {
        let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let result = (|| -> windows::core::Result<()> {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.SetPath(&HSTRING::from(target.as_os_str()))?;
            if let Some(dir) = target.parent() {
                link.SetWorkingDirectory(&HSTRING::from(dir.as_os_str()))?;
            }
            link.SetDescription(&HSTRING::from(description))?;
            let file: IPersistFile = link.cast()?;
            file.Save(&HSTRING::from(lnk.as_os_str()), true)?;
            Ok(())
        })();
        if init.is_ok() {
            CoUninitialize();
        }
        result.map_err(|e| format!("Could not create the shortcut: {}", e.message()))
    }
}

// ---------------------------------------------------------------------------
// Installed copies
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub version: String,
    pub location: String,
    pub uninstall_string: String,
    pub display_icon: String,
    pub per_user: bool,
    /// The program of a portable copy ForgeDock unpacked.
    pub portable: Option<PathBuf>,
}

fn name_matches(display_name: &str, want: &str) -> bool {
    let have = display_name.trim().to_lowercase();
    let want = want.trim().to_lowercase();
    if want.is_empty() {
        return false;
    }
    match have.strip_prefix(&want) {
        Some(rest) => rest.is_empty() || rest.starts_with([' ', '(']),
        None => false,
    }
}

/// Exact key name, or DisplayName and Publisher together.
pub fn matches(entry: &RegEntry, d: &Detect) -> bool {
    let by_key = !d.key.is_empty() && entry.key_name.eq_ignore_ascii_case(&d.key);
    let by_name = !d.publisher.trim().is_empty()
        && name_matches(&entry.display_name, &d.display_name)
        && entry
            .publisher
            .to_lowercase()
            .contains(&d.publisher.trim().to_lowercase());
    by_key || by_name
}

/// The installed copy of an entry, preferring an exact key match.
pub fn find(entries: &[RegEntry], d: &Detect) -> Option<Found> {
    let entry = entries
        .iter()
        .find(|r| !d.key.is_empty() && r.key_name.eq_ignore_ascii_case(&d.key))
        .or_else(|| entries.iter().find(|r| matches(r, d)))?;
    Some(Found {
        version: entry.display_version.trim().to_string(),
        location: entry
            .install_location
            .trim()
            .trim_end_matches('\\')
            .to_string(),
        uninstall_string: entry.uninstall_string.clone(),
        display_icon: entry.display_icon.clone(),
        per_user: entry.per_user,
        portable: None,
    })
}

fn guid_ok(g: &str) -> bool {
    g.len() == 38
        && g.starts_with('{')
        && g.ends_with('}')
        && g[1..37].chars().enumerate().all(|(i, c)| {
            if [8, 13, 18, 23].contains(&i) {
                c == '-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
}

/// The command that starts an app's own registered uninstaller:
/// Windows Installer for an MSI product code, otherwise an `unins*.exe` /
/// `uninstall*.exe` program given by its full path.
pub fn uninstall_launch(e: &Entry, found: &Found) -> Result<Launch, String> {
    let cmd = found.uninstall_string.trim();
    if cmd.is_empty() {
        return Err("No uninstaller is registered for this app.".into());
    }
    let lower = cmd.to_ascii_lowercase();
    let first = lower
        .split_whitespace()
        .next()
        .unwrap_or("")
        .trim_matches('"');
    if first == "msiexec.exe" || first == "msiexec" || first.ends_with("\\msiexec.exe") {
        let guid = cmd
            .find('{')
            .and_then(|i| cmd.get(i..i + 38))
            .filter(|g| guid_ok(g))
            .ok_or_else(|| format!("The registered uninstaller is not the expected one: {cmd}"))?;
        return Ok(Launch {
            file: system_dir().join("msiexec.exe").display().to_string(),
            params: format!("/x {guid}"),
        });
    }
    let (program, params) = split_command(cmd)
        .ok_or_else(|| "No uninstaller is registered for this app.".to_string())?;
    let path = PathBuf::from(&program);
    let file = path
        .file_name()
        .and_then(|f| f.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let known = !e.uninstall_exe.is_empty() && glob_match(&e.uninstall_exe, &file);
    if !path.is_absolute() || !file.ends_with(".exe") || !(file.starts_with("unins") || known) {
        return Err(format!(
            "The registered uninstaller is not the expected one: {program}"
        ));
    }
    Ok(Launch {
        file: program,
        params,
    })
}

/// `"C:\x\vlc.exe",0` -> `C:\x\vlc.exe`.
fn icon_path(display_icon: &str) -> Option<PathBuf> {
    let t = display_icon.trim();
    let t = match t.rsplit_once(',') {
        Some((p, n))
            if n.trim()
                .trim_start_matches('-')
                .chars()
                .all(|c| c.is_ascii_digit()) =>
        {
            p
        }
        _ => t,
    };
    let t = t.trim().trim_matches('"');
    (!t.is_empty()).then(|| PathBuf::from(t))
}

/// Where the program of an installed copy is: the portable copy, the
/// install folder, the folder of the registered icon, or Windows' App Paths
/// entry (`app_path`). `exists` is the file check (a parameter for tests).
pub fn open_launch(
    e: &Entry,
    found: &Found,
    app_path: Option<String>,
    exists: &dyn Fn(&Path) -> bool,
) -> Result<Launch, String> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(p) = &found.portable {
        candidates.push(p.clone());
    }
    if simple_exe(&e.exe) {
        if !found.location.is_empty() {
            candidates.push(PathBuf::from(&found.location).join(&e.exe));
        }
        if let Some(icon) = icon_path(&found.display_icon) {
            if icon
                .file_name()
                .is_some_and(|f| f.to_string_lossy().eq_ignore_ascii_case(&e.exe))
            {
                candidates.push(icon.clone());
            }
            if let Some(dir) = icon.parent() {
                candidates.push(dir.join(&e.exe));
            }
        }
        if let Some(p) = app_path {
            let p = PathBuf::from(p.trim().trim_matches('"'));
            if p.file_name()
                .is_some_and(|f| f.to_string_lossy().eq_ignore_ascii_case(&e.exe))
            {
                candidates.push(p);
            }
        }
    }
    candidates
        .into_iter()
        .find(|p| p.is_absolute() && exists(p))
        .map(|p| Launch {
            file: p.display().to_string(),
            params: String::new(),
        })
        .ok_or_else(|| format!("ForgeDock could not find {}'s program file.", e.name))
}

/// Windows' App Paths entry for a program name, current user first.
pub fn app_path(exe: &str) -> Option<String> {
    use winreg::enums::*;
    use winreg::RegKey;
    if !simple_exe(exe) {
        return None;
    }
    let key = format!("Software\\Microsoft\\Windows\\CurrentVersion\\App Paths\\{exe}");
    [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
        .into_iter()
        .find_map(|root| {
            RegKey::predef(root)
                .open_subkey_with_flags(&key, KEY_READ)
                .ok()?
                .get_value::<String, _>("")
                .ok()
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_list_is_valid_and_complete() {
        let cat = Catalog::embedded();
        let ids: Vec<&str> = cat.apps.iter().map(|e| e.id.as_str()).collect();
        for id in [
            "vlc",
            "mpc-hc",
            "misterdownloadmanager",
            "photocraft",
            "wordcraft",
            "gridcraft",
            "firefox",
            "sumatrapdf",
            "7zip",
            "qbittorrent",
            "everything",
            "obs-studio",
            "powertoys",
        ] {
            assert!(ids.contains(&id), "{id}");
        }
        for e in &cat.apps {
            assert!(!e.author.is_empty() && !e.licence.is_empty(), "{}", e.id);
            assert!(
                !e.description.is_empty() && !e.category.is_empty(),
                "{}",
                e.id
            );
            assert!(!e.exe.is_empty(), "{}", e.id);
            assert!(!e.detect.display_name.is_empty(), "{}", e.id);
            assert!(!e.pages().is_empty(), "{}", e.id);
        }
        let vlc = cat.get("vlc").unwrap();
        assert_eq!(vlc.winget, "VideoLAN.VLC");
        assert_eq!(vlc.quick_args(), "/L=1033 /S");
        assert!(matches!(vlc.install, Install::Direct { .. }));
        assert_eq!(cat.get("mpc-hc").unwrap().winget, "clsid2.mpc-hc");
        // No logo is embedded: icons are fetched from the owners at runtime.
        assert!(cat.get("mpc-hc").unwrap().icon.is_empty());
        assert_eq!(
            cat.categories(),
            vec!["Graphics", "Internet", "Media", "Office", "Utilities"]
        );
    }

    /// The seven apps added in 1.4.0: where they come from, how they are
    /// checked, their documented quiet switch, and how they are found.
    #[test]
    fn new_free_apps_are_complete_and_strict() {
        let cat = Catalog::embedded();
        let get = |id: &str| cat.get(id).unwrap().clone();
        for id in [
            "firefox",
            "sumatrapdf",
            "7zip",
            "qbittorrent",
            "everything",
            "obs-studio",
            "powertoys",
        ] {
            let e = get(id);
            assert!(embedded_icon(id).is_some(), "{id}: bundled icon");
            let img = image::load_from_memory(embedded_icon(id).unwrap()).unwrap();
            assert!(
                img.width() <= 128 && img.height() <= 128,
                "{id}: icon at most 128 px"
            );
            assert!(!e.winget.is_empty(), "{id}");
            // A quiet switch is listed only with the publisher's page that documents it.
            assert_eq!(e.quick_args().is_empty(), e.quiet_doc.is_empty(), "{id}");
            if !e.quiet_doc.is_empty() {
                assert!(net::parse_https(&e.quiet_doc).is_some(), "{id}");
            }
            // Everything is downloaded with a published SHA-256 or a required signer.
            let has_sum = match &e.install {
                Install::GithubRelease { .. } => true,
                Install::Direct {
                    checksum_url,
                    checksum_suffix,
                    ..
                } => !checksum_url.is_empty() || !checksum_suffix.is_empty(),
                _ => false,
            };
            assert!(has_sum || !e.signer.is_empty(), "{id}: checksum or signer");
        }
        assert_eq!(get("firefox").quick_args(), "/S");
        assert_eq!(get("7zip").quick_args(), "/S");
        assert_eq!(get("everything").quick_args(), "/S");
        assert_eq!(get("sumatrapdf").quick_args(), "-install -silent");
        assert_eq!(get("powertoys").quick_args(), "/quiet");
        // No publisher documentation of a quiet switch: their setup opens.
        assert_eq!(get("obs-studio").quick_args(), "");
        assert_eq!(get("qbittorrent").quick_args(), "");
        assert_eq!(get("everything").licence_badge(), "Freeware");
        for id in [
            "firefox",
            "sumatrapdf",
            "7zip",
            "qbittorrent",
            "obs-studio",
            "powertoys",
        ] {
            assert_eq!(get(id).licence_badge(), "Open source", "{id}");
        }
        assert_eq!(get("firefox").signer, "Mozilla Corporation");
        assert_eq!(get("powertoys").signer, "Microsoft Corporation");
        // Firefox: the official latest-ssl address with its query is accepted,
        // a look-alike host or an odd query is not.
        let ff = get("firefox");
        assert!(ff.on_official_host(
            "https://download.mozilla.org/?product=firefox-latest-ssl&os=win64&lang=en-US"
        ));
        assert!(!ff.on_official_host(
            "https://download.mozilla.org.evil.example/?product=firefox-latest-ssl"
        ));
        assert!(!ff.on_official_host("https://download.mozilla.org/?product=x&next=https://evil"));
        assert!(!ff.on_official_host("https://download.mozilla.org/x?a=%2e%2e"));
        assert_eq!(ff.source_label(), "download.mozilla.org");
        // The documentation link can be opened from the app's page.
        assert!(ff.pages().contains(&ff.quiet_doc));
    }

    #[test]
    fn versions_from_publishers_pages() {
        let json = r#"{"FIREFOX_NIGHTLY":"164.0a1","LATEST_FIREFOX_VERSION":"162.0.1"}"#;
        assert_eq!(
            pick_version(json, "json:LATEST_FIREFOX_VERSION").as_deref(),
            Some("162.0.1")
        );
        assert_eq!(pick_version(json, "json:MISSING"), None);
        let page = r#"<a href="/Everything-1.4.1.1032.x86-Setup.exe">x86</a>
            <a href="/Everything-1.4.1.1032.x64-Setup.exe">x64</a>
            <a href="/Everything-1.5.0.1424b.x64-Setup.exe">beta</a>
            <a href="/Everything-1.4.1.1030.x64-Setup.exe">old</a>"#;
        assert_eq!(
            pick_version(page, "between:Everything-|.x64-Setup.exe").as_deref(),
            Some("1.4.1.1032"),
            "the highest plain version; the 1.5 beta is skipped"
        );
        let sumatra = r#"<a href="/dl/rel/3.6.1/SumatraPDF-3.6.1-64-install.exe">"#;
        assert_eq!(
            pick_version(sumatra, "between:SumatraPDF-|-64-install.exe").as_deref(),
            Some("3.6.1")
        );
        assert_eq!(
            pick_version("<html></html>", "between:SumatraPDF-|-64-install.exe"),
            None
        );
        // Sums with spaces in names (Mozilla) and with a star (voidtools).
        let h = "bddeb1a597f3019cb8229393c81b87e9e912f1a9b1ddd2989468ba7ed46bb4a9";
        let sums = format!("{h}  win64/en-US/Firefox Setup 162.0.1.exe\n{}  win64/en-US/Firefox Setup 162.0.1.msi\n", "0".repeat(64));
        assert_eq!(
            parse_checksum(&sums, "win64/en-US/Firefox Setup 162.0.1.exe").as_deref(),
            Some(h)
        );
        let vt = format!(
            "{h} *Everything-1.4.1.1032.x64-Setup.exe\n#x64:\n{} *Everything.exe\n",
            "1".repeat(64)
        );
        assert_eq!(
            parse_checksum(&vt, "Everything-1.4.1.1032.x64-Setup.exe").as_deref(),
            Some(h)
        );
        assert_eq!(parse_checksum(&vt, "Everything-1.4.1.1032.x64.zip"), None);
    }

    #[test]
    fn excluded_variants_are_never_picked() {
        let cat = Catalog::embedded();
        let qbt = cat.get("qbittorrent").unwrap();
        let asset = |name: &str| github::Asset {
            name: name.into(),
            size: 1,
            url: format!(
                "https://github.com/qbittorrent/qBittorrent/releases/download/release-5.3.1/{name}"
            ),
            sha256: Some("a".repeat(64)),
        };
        let rel = Release {
            tag: "release-5.3.1".into(),
            published: String::new(),
            notes: String::new(),
            page: String::new(),
            assets: vec![
                asset("qbittorrent_5.3.1_lt12_x64_setup.exe"),
                asset("qbittorrent_5.3.1_lt12_x64_setup.exe.asc"),
                asset("qbittorrent_5.3.1_x64_setup.exe"),
            ],
        };
        let l = from_release(qbt, &rel);
        assert_eq!(l.version, "5.3.1");
        assert_eq!(l.setup.unwrap().name, "qbittorrent_5.3.1_x64_setup.exe");
    }

    #[test]
    fn known_uninstallers_of_the_new_apps() {
        let cat = Catalog::embedded();
        let found = |cmd: &str| Found {
            version: "1".into(),
            location: String::new(),
            uninstall_string: cmd.into(),
            display_icon: String::new(),
            per_user: true,
            portable: None,
        };
        let ff = cat.get("firefox").unwrap();
        let l = uninstall_launch(
            ff,
            &found("\"C:\\Program Files\\Mozilla Firefox\\uninstall\\helper.exe\""),
        )
        .unwrap();
        assert!(l.file.ends_with("helper.exe"));
        let su = cat.get("sumatrapdf").unwrap();
        let l = uninstall_launch(
            su,
            &found("\"C:\\Users\\A\\AppData\\Local\\SumatraPDF\\SumatraPDF.exe\" -uninstall"),
        )
        .unwrap();
        assert_eq!(l.params, "-uninstall");
        let pt = cat.get("powertoys").unwrap();
        assert!(uninstall_launch(pt, &found("\"C:\\Users\\A\\AppData\\Local\\Package Cache\\{X}\\PowerToysUserSetup-0.102.3290.0-x64.exe\"  /uninstall")).is_ok());
        // Another app's program is still refused, and helper.exe only for Firefox.
        assert!(uninstall_launch(su, &found("\"C:\\x\\helper.exe\"")).is_err());
        assert!(uninstall_launch(ff, &found("\"C:\\Windows\\System32\\cmd.exe\" /c x")).is_err());
        // The new apps are found by their uninstall entries.
        let reg = |key: &str, name: &str, publisher: &str| RegEntry {
            key_name: key.into(),
            display_name: name.into(),
            display_version: "1".into(),
            publisher: publisher.into(),
            ..Default::default()
        };
        assert!(matches(
            &reg("Mozilla Firefox", "Mozilla Firefox (x64 en-US)", "Mozilla"),
            &ff.detect
        ));
        assert!(matches(
            &reg(
                "Mozilla Firefox 162.0.1 (x64 en-US)",
                "Mozilla Firefox (x64 en-US)",
                "Mozilla"
            ),
            &ff.detect
        ));
        assert!(matches(
            &reg("{GUID}", "PowerToys (Preview) x64", "Microsoft Corporation"),
            &pt.detect
        ));
        assert!(!matches(
            &reg("{GUID}", "PowerToys (Preview) x64", "Someone"),
            &pt.detect
        ));
        assert!(matches(
            &reg("7-Zip", "7-Zip 26.06 (x64)", "Igor Pavlov"),
            &cat.get("7zip").unwrap().detect
        ));
        assert!(matches(
            &reg("OBS Studio", "OBS Studio", "OBS Project"),
            &cat.get("obs-studio").unwrap().detect
        ));
    }

    fn entry(json: &str) -> Result<Catalog, String> {
        Catalog::parse(&format!(r#"{{"schema":1,"apps":[{json}]}}"#))
    }

    #[test]
    fn rejects_unsafe_entries() {
        let ok = r#"{"id":"x","name":"X","repo":"a/b","install":{"type":"github_release","setup":"X-*.exe"}}"#;
        assert!(entry(ok).is_ok());
        for bad in [
            // GitHub source without a repo.
            r#"{"id":"x","name":"X","install":{"type":"github_release","setup":"X.exe"}}"#,
            // Icon from another account.
            r#"{"id":"x","name":"X","repo":"a/b","icon":"https://raw.githubusercontent.com/evil/b/main/i.png"}"#,
            r#"{"id":"x","name":"X","repo":"a/b","icon":"https://example.com/a/b/main/i.png"}"#,
            r#"{"id":"x","name":"X","repo":"a/b","icon":"https://raw.githubusercontent.com/a/b/../../evil/x.png"}"#,
            // Direct source off its hosts, or over HTTP, or without checksums.
            r#"{"id":"x","name":"X","install":{"type":"direct","hosts":["dl.example.org"],"version_url":"https://evil.example/v","setup_url":"https://dl.example.org/{version}/x.exe","checksum_suffix":".sha256"}}"#,
            r#"{"id":"x","name":"X","install":{"type":"direct","hosts":["dl.example.org"],"version_url":"http://dl.example.org/v","setup_url":"https://dl.example.org/x.exe","checksum_suffix":".sha256"}}"#,
            r#"{"id":"x","name":"X","install":{"type":"direct","hosts":["dl.example.org"],"version_url":"https://dl.example.org/v","setup_url":"https://dl.example.org/x.exe","checksum_suffix":""}}"#,
            // Switches with shell characters.
            r#"{"id":"x","name":"X","repo":"a/b","install":{"type":"github_release","setup":"X.exe","quick_args":"/S & calc"}}"#,
            r#"{"id":"x","name":"X","repo":"a/b","exe":"..\\evil.exe"}"#,
            r#"{"id":"x","name":"X","winget":"bad id; rm"}"#,
            r#"{"id":"x","name":"X","homepage":"http://example.com"}"#,
            r#"{"id":"../x","name":"X"}"#,
        ] {
            assert!(entry(bad).is_err(), "{bad}");
        }
        assert!(Catalog::parse(r#"{"schema":2,"apps":[]}"#).is_err());
        let dup = r#"{"id":"x","name":"X"},{"id":"x","name":"Y"}"#;
        assert!(entry(dup).is_err());
    }

    #[test]
    fn version_and_checksum_files() {
        let status = "3.0.24\nhttp://get.videolan.org/vlc/3.0.24/win64/vlc-3.0.24-win64.exe\nVLC 3.0.24 is a security update.\n";
        let (v, notes) = parse_version_file(status).unwrap();
        assert_eq!(v, "3.0.24");
        assert_eq!(notes, "VLC 3.0.24 is a security update.");
        assert!(parse_version_file("<html>").is_none());
        assert!(parse_version_file("").is_none());
        let h = "d711e1e1fe52052748c39080c7dce63f6b7e4c315efedf1774a3f1957b782ff3";
        assert_eq!(
            parse_checksum(
                &format!("{h}  vlc-3.0.24-win64.exe\n"),
                "vlc-3.0.24-win64.exe"
            ),
            Some(h.to_string())
        );
        assert_eq!(
            parse_checksum(&format!("{}\n", h.to_uppercase()), "x.exe"),
            Some(h.to_string())
        );
        assert_eq!(parse_checksum(&format!("{h}  other.exe"), "x.exe"), None);
        assert_eq!(parse_checksum("not a hash  x.exe", "x.exe"), None);
    }

    fn reg(key: &str, name: &str, publisher: &str, uninstall: &str) -> RegEntry {
        RegEntry {
            key_name: key.into(),
            display_name: name.into(),
            display_version: "1.2.3".into(),
            uninstall_string: uninstall.into(),
            publisher: publisher.into(),
            ..Default::default()
        }
    }

    #[test]
    fn detection() {
        let cat = Catalog::embedded();
        let vlc = &cat.get("vlc").unwrap().detect;
        let mpc = &cat.get("mpc-hc").unwrap().detect;
        let photo = &cat.get("photocraft").unwrap().detect;
        assert!(matches(
            &reg("VLC media player", "VLC media player", "VideoLAN", ""),
            vlc
        ));
        // Same name, someone else's package: not VLC.
        assert!(!matches(
            &reg("{X}", "VLC media player", "Somebody", ""),
            vlc
        ));
        assert!(matches(
            &reg("{OTHER}_is1", "MPC-HC 2.8.5 (64-bit)", "MPC-HC Team", ""),
            mpc
        ));
        assert!(matches(
            &reg(
                "{2acbf1fa-f5c3-4b19-a774-b22a31f231b9}_is1",
                "Renamed",
                "",
                ""
            ),
            mpc
        ));
        assert!(!matches(&reg("{Y}", "MPC-HCX", "MPC-HC Team", ""), mpc));
        assert!(matches(
            &reg("{GUID}", "PhotoCraft", "Learning Machines LLC", ""),
            photo
        ));
        assert!(!matches(
            &reg("{GUID}", "PhotoCraft Pro", "Other Corp", ""),
            photo
        ));
        let found = find(
            &[reg("{GUID}", "PhotoCraft", "Learning Machines LLC", "")],
            photo,
        )
        .unwrap();
        assert_eq!(found.version, "1.2.3");
    }

    #[test]
    fn uninstallers() {
        let cat = Catalog::embedded();
        let vlc = cat.get("vlc").unwrap();
        let mut f = Found {
            version: "1".into(),
            location: String::new(),
            uninstall_string: "MsiExec.exe /X{D9660F32-2D0A-4ABE-B73D-17BE25F1542C}".into(),
            display_icon: String::new(),
            per_user: true,
            portable: None,
        };
        let l = uninstall_launch(vlc, &f).unwrap();
        assert!(l
            .file
            .to_ascii_lowercase()
            .ends_with("\\system32\\msiexec.exe"));
        assert_eq!(l.params, "/x {D9660F32-2D0A-4ABE-B73D-17BE25F1542C}");
        // An MSI "repair" entry still uninstalls, never runs anything else.
        f.uninstall_string = "MsiExec.exe /I{D9660F32-2D0A-4ABE-B73D-17BE25F1542C}".into();
        assert_eq!(
            uninstall_launch(vlc, &f).unwrap().params,
            "/x {D9660F32-2D0A-4ABE-B73D-17BE25F1542C}"
        );
        f.uninstall_string = "\"C:\\Program Files\\VideoLAN\\VLC\\uninstall.exe\"".into();
        assert_eq!(
            uninstall_launch(vlc, &f).unwrap().file,
            "C:\\Program Files\\VideoLAN\\VLC\\uninstall.exe"
        );
        f.uninstall_string = "\"C:\\Program Files\\MPC-HC\\unins000.exe\"".into();
        assert!(uninstall_launch(vlc, &f).is_ok());
        for bad in [
            "",
            "cmd.exe /c del x",
            "\"C:\\Windows\\System32\\cmd.exe\" /c rd /s /q C:\\",
            "uninstall.exe",
            "MsiExec.exe /X{not-a-guid}",
            "MsiExec.exe /X{D9660F32-2D0A-4ABE-B73D-17BE25F1542C}&calc",
            "\"C:\\Apps\\X\\setup.exe\" /uninstall",
            "rundll32.exe x.dll,Uninstall",
        ] {
            f.uninstall_string = bad.into();
            let r = uninstall_launch(vlc, &f);
            // The one with a trailing "&calc" still yields only "/x {GUID}".
            if let Ok(l) = &r {
                assert!(
                    l.params.starts_with("/x {") && l.params.len() == 41,
                    "{bad}"
                );
            } else {
                assert!(r.is_err(), "{bad}");
            }
        }
    }

    #[test]
    fn open_finds_the_program() {
        let cat = Catalog::embedded();
        let vlc = cat.get("vlc").unwrap();
        let found = Found {
            version: "3.0.24".into(),
            location: "C:\\Program Files\\VideoLAN\\VLC".into(),
            uninstall_string: String::new(),
            display_icon: "C:\\Program Files\\VideoLAN\\VLC\\vlc.exe,0".into(),
            per_user: false,
            portable: None,
        };
        let yes = |_: &Path| true;
        assert_eq!(
            open_launch(vlc, &found, None, &yes).unwrap().file,
            "C:\\Program Files\\VideoLAN\\VLC\\vlc.exe"
        );
        // MSI installs often have no InstallLocation: App Paths is used.
        let photo = cat.get("photocraft").unwrap();
        let msi = Found {
            location: String::new(),
            display_icon: "C:\\Windows\\Installer\\{GUID}\\PhotocraftIcon.exe".into(),
            ..found.clone()
        };
        let only_app_path = |p: &Path| {
            p == Path::new(
                "C:\\Users\\A\\AppData\\Local\\Programs\\ArtCraft\\PhotoCraft\\photocraft.exe",
            )
        };
        assert_eq!(
            open_launch(
                photo,
                &msi,
                Some("\"C:\\Users\\A\\AppData\\Local\\Programs\\ArtCraft\\PhotoCraft\\photocraft.exe\"".into()),
                &only_app_path
            )
            .unwrap()
            .file,
            "C:\\Users\\A\\AppData\\Local\\Programs\\ArtCraft\\PhotoCraft\\photocraft.exe"
        );
        // An App Paths entry for a different program is ignored.
        assert!(open_launch(photo, &msi, Some("C:\\evil\\x.exe".into()), &|_| false).is_err());
    }

    #[test]
    fn installer_commands() {
        let cat = Catalog::embedded();
        let grid = cat.get("gridcraft").unwrap();
        let msi = Path::new("C:\\Temp\\dl\\gridcraft-0.20.0-windows-x64.msi");
        let normal = installer_launch(grid, msi, false).unwrap();
        assert!(normal.file.to_ascii_lowercase().ends_with("msiexec.exe"));
        assert_eq!(
            normal.params,
            "/i \"C:\\Temp\\dl\\gridcraft-0.20.0-windows-x64.msi\""
        );
        let quick = installer_launch(grid, msi, true).unwrap();
        assert!(quick.params.ends_with(" /qn"));
        let mpc = cat.get("mpc-hc").unwrap();
        let exe = Path::new("C:\\Temp\\dl\\MPC-HC.2.8.5.x64.exe");
        let l = installer_launch(mpc, exe, false).unwrap();
        assert_eq!(l.params, "", "the publisher's installer runs normally");
        assert!(
            installer_launch(mpc, exe, true).is_err(),
            "no documented quick install"
        );
        let vlc = cat.get("vlc").unwrap();
        let v = Path::new("C:\\Temp\\dl\\vlc-3.0.24-win64.exe");
        assert_eq!(installer_launch(vlc, v, true).unwrap().params, "/L=1033 /S");
        assert!(installer_launch(vlc, Path::new("vlc.exe"), false).is_err());
        assert!(installer_launch(vlc, Path::new("C:\\x\\notes.zip"), false).is_err());
    }

    #[test]
    fn winget_commands() {
        let cat = Catalog::embedded();
        let w = Path::new("C:\\Users\\A\\AppData\\Local\\Microsoft\\WindowsApps\\winget.exe");
        let l = winget_launch(w, cat.get("vlc").unwrap()).unwrap();
        assert_eq!(
            l.params,
            "install --id VideoLAN.VLC --exact --source winget --interactive"
        );
        assert!(winget_launch(w, cat.get("photocraft").unwrap()).is_err());
    }
}
